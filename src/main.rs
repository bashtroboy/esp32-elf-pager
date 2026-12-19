//! esp32-elf-pager: send emoji between ESP32 boards over ESP-NOW.
//!
//! - Tap the BOOT/PRG button (GPIO0) to cycle through the messages.
//! - Hold it for most of a second to send the selected message to every board in range.
//! - A board that receives a message shows it on its screen, or, without a screen, flashes
//!   its LEDs very fast for 5 seconds. It also plays the message's tune (stub for now).
//!
//! The EN/RST button can't be used for this: it holds the chip in reset, so no code runs
//! while it's pressed and the press can't be timed.
//!
//! Radio: ESP-NOW broadcast on Wi-Fi channel 1, no router or pairing. Each send goes out a
//! few times because broadcasts aren't acknowledged; receivers drop the repeats. Receivers
//! never forward, so messages only reach boards in direct range.
//!
//! The Heltecs also send and listen on LoRa (see `lora.rs`), which reaches much further.
//! A send that arrives over both radios carries the same sender MAC and nonce, so it's
//! shown once.

#![no_std]
#![no_main]

extern crate alloc;

mod button;
mod buzzer;
#[cfg(feature = "screen")]
mod display;
#[cfg_attr(not(feature = "screen"), allow(dead_code))]
mod emoji_art;
mod leds;
#[cfg(feature = "lora")]
mod lora;
mod message;
#[cfg(feature = "screen")]
mod splash_art;

#[cfg(any(
    all(feature = "devkit", feature = "heltec"),
    all(feature = "heltec-v3", feature = "heltec-v4"),
))]
compile_error!("Pick one board feature. Use `cargo devkit`, `cargo heltec` or `cargo heltec4`.");

use esp_backtrace as _;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::interrupt::software::SoftwareInterruptControl;
use esp_hal::main;
use esp_hal::ram;
use esp_hal::rng::Rng;
use esp_hal::time::{Duration, Instant};
use esp_hal::timer::timg::TimerGroup;
use esp_println::println;
use esp_radio::esp_now::{BROADCAST_ADDRESS, EspNow};

use button::{Button, Press};
use buzzer::Buzzer;
use leds::Leds;
use message::Message;

esp_bootloader_esp_idf::esp_app_desc!();

/// Each send is broadcast this many times, this far apart.
const SEND_REPEATS: u32 = 3;
const SEND_GAP_MS: u64 = 30;

/// How many recent sends (sender MAC, nonce) to remember, so repeats are ignored even when
/// several boards send at once and their broadcasts interleave.
const RECENT_SENDS: usize = 8;

#[cfg(feature = "devkit")]
const BOARD: &str = "ESP32 DevKit";
#[cfg(feature = "heltec-v3")]
const BOARD: &str = "Heltec WiFi LoRa 32 V3";
#[cfg(feature = "heltec-v4")]
const BOARD: &str = "Heltec WiFi LoRa 32 V4";

#[main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default());

    // Wi-Fi needs a heap and a scheduler, and the scheduler must start before the radio.
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: 64 * 1024);
    esp_alloc::heap_allocator!(size: 36 * 1024);
    let timg0 = TimerGroup::new(p.TIMG0);
    let sw_interrupt = SoftwareInterruptControl::new(p.SW_INTERRUPT);
    esp_rtos::start(timg0.timer0, sw_interrupt.software_interrupt0);

    println!("esp32-elf-pager: {} starting", BOARD);

    let mut selected = Message::ThumbsUp;

    // BOOT/PRG button on both boards: GPIO0 to GND when pressed.
    let mut button = Button::new(Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)));

    // ----- Board pins -----

    // DevKit: blue onboard LED on GPIO2, external LED on GPIO4. No screen.
    #[cfg(feature = "devkit")]
    let mut out = Feedback {
        leds: Leds::new(
            Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
            Some(Output::new(p.GPIO4, Level::Low, OutputConfig::default())),
        ),
    };

    // Heltec V3 and V4 (S3R2): white LED on GPIO35. OLED on I2C (SDA 17, SCL 18), reset on GPIO21,
    // powered through the Vext switch on GPIO36 (low = on).
    #[cfg(feature = "heltec")]
    let (_vext, _oled_reset, mut out) = {
        use esp_hal::i2c::master::{Config as I2cConfig, I2c};
        use esp_hal::time::Rate;

        let vext = Output::new(p.GPIO36, Level::Low, OutputConfig::default());
        wait_ms(50); // let the OLED power settle
        let mut oled_reset = Output::new(p.GPIO21, Level::Low, OutputConfig::default());
        wait_ms(20);
        oled_reset.set_high();
        wait_ms(20);

        let i2c = I2c::new(p.I2C0, I2cConfig::default().with_frequency(Rate::from_khz(400)))
            .expect("I2C config")
            .with_sda(p.GPIO17)
            .with_scl(p.GPIO18);
        let display = display::Display::new(i2c, selected);
        if display.is_none() {
            println!("esp32-elf-pager: no screen found, using the LED instead");
        }

        let leds = Leds::new(Output::new(p.GPIO35, Level::Low, OutputConfig::default()), None);
        (vext, oled_reset, Feedback { leds, display })
    };

    let mut buzzer = Buzzer::new();

    // ----- Radio -----

    // The controller must stay alive: dropping it shuts Wi-Fi down.
    let (_controller, interfaces) =
        esp_radio::wifi::new(p.WIFI, Default::default()).expect("Wi-Fi init failed");
    // The MAC that ESP-NOW frames carry as their source address.
    #[cfg_attr(not(feature = "lora"), allow(unused_variables))]
    let my_mac = interfaces.station.mac_address();
    let mut esp_now = interfaces.esp_now;
    let rng = Rng::new();

    // Heltec V3 and V4: SX1262 on SPI (SCK 9, MOSI 10, MISO 11, CS 8), reset on GPIO12,
    // BUSY on GPIO13, interrupts on DIO1 = GPIO14.
    #[cfg(feature = "lora")]
    let mut lora = {
        use esp_hal::spi::Mode;
        use esp_hal::spi::master::{Config as SpiConfig, Spi};
        use esp_hal::time::Rate;

        // V4: the front-end module is powered by GPIO7 and enabled by GPIO2. GPIO2 is
        // strapped by the board at power-up to say which FEM is fitted: high for the V4.3's
        // KCT8103L (TX/RX select on GPIO5), low for the V4.2's GC1109 (on GPIO46).
        #[cfg(feature = "heltec-v4")]
        let fem = {
            let mut gpio2 = p.GPIO2;
            let kct8103l = Input::new(gpio2.reborrow(), InputConfig::default()).is_high();
            let power = Output::new(p.GPIO7, Level::High, OutputConfig::default());
            let enable = Output::new(gpio2, Level::High, OutputConfig::default());
            let tx = if kct8103l {
                println!("esp32-elf-pager: LoRa front end is a KCT8103L (V4.3)");
                Output::new(p.GPIO5, Level::Low, OutputConfig::default())
            } else {
                println!("esp32-elf-pager: LoRa front end is a GC1109 (V4.2)");
                Output::new(p.GPIO46, Level::Low, OutputConfig::default())
            };
            wait_ms(1);
            Some(lora::Fem { power, enable, tx })
        };
        #[cfg(not(feature = "heltec-v4"))]
        let fem = None;

        let spi = Spi::new(p.SPI2, SpiConfig::default().with_frequency(Rate::from_mhz(8)).with_mode(Mode::_0))
            .expect("SPI config")
            .with_sck(p.GPIO9)
            .with_mosi(p.GPIO10)
            .with_miso(p.GPIO11);
        match lora::Lora::new(
            spi,
            Output::new(p.GPIO8, Level::High, OutputConfig::default()),
            Output::new(p.GPIO12, Level::High, OutputConfig::default()),
            Input::new(p.GPIO13, InputConfig::default()),
            Input::new(p.GPIO14, InputConfig::default()),
            fem,
        ) {
            Ok(lora) => {
                println!("esp32-elf-pager: LoRa ready");
                Some(lora)
            }
            Err(e) => {
                println!("esp32-elf-pager: LoRa radio not working ({:?}), using ESP-NOW only", e);
                None
            }
        }
    };

    out.ready(selected);
    println!("esp32-elf-pager: ready. Tap BOOT to pick a message, hold to send. Selected: {}", selected.name());

    // Recent messages shown, as (sender MAC, nonce), so repeats of one send are ignored.
    let mut recent = RecentSends::new();

    loop {
        match button.poll() {
            Some(_) if out.wake() => println!("esp32-elf-pager: screen woken"),
            Some(Press::Short) => {
                selected = selected.next();
                println!("esp32-elf-pager: selected {}", selected.name());
                out.selected(selected);
            }
            Some(Press::Long) => {
                let nonce = rng.random();
                // LoRa first: it transmits in the background while ESP-NOW sends.
                #[cfg(feature = "lora")]
                let lora_ok = match &mut lora {
                    Some(l) => {
                        l.send(&message::encode_lora(selected, nonce, my_mac), rng.random());
                        true
                    }
                    None => false,
                };
                #[cfg(not(feature = "lora"))]
                let lora_ok = false;
                let ok = send(&mut esp_now, selected, nonce, &mut out);
                out.sent(ok > 0 || lora_ok);
            }
            None => {}
        }

        while let Some(rx) = esp_now.receive() {
            let Some((message, nonce)) = message::decode(rx.data()) else { continue };
            let from = rx.info.src_address;
            if !recent.insert(from, nonce) {
                continue;
            }
            println!(
                "esp32-elf-pager: {} from {} via ESP-NOW (rssi {})",
                message.name(), Mac(from), rx.info.rx_control.rssi
            );
            out.received(message, from);
            buzzer.play(message);
        }

        #[cfg(feature = "lora")]
        if let Some(l) = &mut lora
            && let Some(rx) = l.poll()
            && let Some((message, nonce, from)) = message::decode_lora(rx.data())
            && recent.insert(from, nonce)
        {
            println!(
                "esp32-elf-pager: {} from {} via LoRa (rssi {}, snr {})",
                message.name(), Mac(from), rx.rssi, rx.snr
            );
            out.received(message, from);
            buzzer.play(message);
        }

        out.tick();
        buzzer.tick();
        wait_ms(10);
    }
}

/// Broadcast `message` a few times. Repeats share the nonce, so receivers show it once.
/// Returns how many of the broadcasts went out.
fn send(esp_now: &mut EspNow<'_>, message: Message, nonce: u32, out: &mut Feedback) -> u32 {
    let packet = message::encode(message, nonce);
    let mut ok = 0;
    for i in 0..SEND_REPEATS {
        match esp_now.send(&BROADCAST_ADDRESS, &packet).and_then(|w| w.wait()) {
            Ok(()) => ok += 1,
            Err(e) => println!("esp32-elf-pager: send {} failed: {:?}", i + 1, e),
        }
        out.tick();
        wait_ms(SEND_GAP_MS);
    }
    println!("esp32-elf-pager: sent {} ({}/{} broadcasts went out)", message.name(), ok, SEND_REPEATS);
    ok
}

/// Prints a MAC address as aa:bb:cc:dd:ee:ff.
struct Mac([u8; 6]);

impl core::fmt::Display for Mac {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let m = self.0;
        write!(f, "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])
    }
}

/// The last few (sender MAC, nonce) pairs seen, oldest overwritten first.
struct RecentSends {
    entries: [Option<([u8; 6], u32)>; RECENT_SENDS],
    next: usize,
}

impl RecentSends {
    fn new() -> Self {
        Self { entries: [None; RECENT_SENDS], next: 0 }
    }

    /// Record a send. Returns false if it was already seen, i.e. this is a repeat.
    fn insert(&mut self, from: [u8; 6], nonce: u32) -> bool {
        let key = Some((from, nonce));
        if self.entries.contains(&key) {
            return false;
        }
        self.entries[self.next] = key;
        self.next = (self.next + 1) % RECENT_SENDS;
        true
    }
}

/// What the user sees: the screen if there is one, otherwise the LEDs.
struct Feedback<'d> {
    leds: Leds<'d>,
    #[cfg(feature = "screen")]
    display: Option<display::Display>,
}

impl Feedback<'_> {
    fn selected(&mut self, message: Message) {
        #[cfg(feature = "screen")]
        if let Some(d) = &mut self.display {
            return d.show_selected(message);
        }
        // Without a screen, pulse out the message's position: 1 for thumbs up, 2 for smiley...
        self.leds.pulses(message.index() as u32 + 1);
    }

    /// At startup. With a screen, the splash stays up until the first button press;
    /// without one, the LEDs pulse out the selected message.
    fn ready(&mut self, message: Message) {
        #[cfg(feature = "screen")]
        if self.display.is_some() {
            return;
        }
        self.leds.pulses(message.index() as u32 + 1);
    }

    /// A send finished. `ok` is false if none of its broadcasts went out.
    fn sent(&mut self, ok: bool) {
        #[cfg(feature = "screen")]
        if let Some(d) = &mut self.display {
            return d.show_sent(ok);
        }
        // Without a screen, a failed send gets no flash.
        if ok {
            self.leds.solid();
        }
    }

    fn received(&mut self, message: Message, from: [u8; 6]) {
        // The LEDs always flash, screen or not, to catch the eye.
        self.leds.fast_blink();
        #[cfg(feature = "screen")]
        if let Some(d) = &mut self.display {
            d.show_received(message, from);
        }
        let _ = (message, from);
    }

    /// If the screen is off or showing the splash, wake it and return true. The button
    /// press that woke it then does nothing else, so a sleeping board never sends blind.
    fn wake(&mut self) -> bool {
        #[cfg(feature = "screen")]
        if let Some(d) = &mut self.display
            && d.is_asleep()
        {
            d.wake();
            return true;
        }
        false
    }

    fn tick(&mut self) {
        #[cfg(feature = "screen")]
        if let Some(d) = &mut self.display {
            d.tick();
        }
        self.leds.tick();
    }
}

/// Busy-wait for `ms` milliseconds. The scheduler is preemptive, so the Wi-Fi task still runs.
fn wait_ms(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {}
}
