//! 128x64 SSD1306 OLED: shows the selected message, sends, and received messages.
//!
//! Layout: the 64x64 emoji fills the left half; text goes on the right.
//!
//! Emoji are animated: each steps through its frames (see `tools/gen_emoji.py`) once per
//! `FRAME_MS`. The QR code has a single frame, so it stays still and scans.
//!
//! The screen starts on the "Elf Pager" splash. After `IDLE_MS` with nothing happening it
//! goes back to the splash, and after `SPLASH_MS` on the splash it switches off to save
//! battery (and the OLED). A button press or a received message switches it back on.

use embedded_graphics::image::{Image, ImageRaw};
use embedded_graphics::mono_font::ascii::{FONT_5X8, FONT_6X10, FONT_6X13_BOLD, FONT_10X20};
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::text::{Baseline, Text};
use esp_hal::Blocking;
use esp_hal::i2c::master::I2c;
use esp_hal::time::{Duration, Instant};
use ssd1306::mode::BufferedGraphicsMode;
use ssd1306::prelude::*;
use ssd1306::{I2CDisplayInterface, Ssd1306};

use crate::emoji_art;
use crate::splash_art;
use crate::message::Message;

/// How long a received message stays on screen.
const RECEIVED_MS: u64 = 5_000;
/// How long the "sent" confirmation stays on screen.
const SENT_MS: u64 = 1_500;
/// Emoji animations step this often. Each step redraws the screen, which takes about 25 ms
/// over I2C.
const FRAME_MS: u64 = 150;
/// The selection screen gives way to the splash after this long without activity.
const IDLE_MS: u64 = 10_000;
/// The splash stays up this long before the screen switches off.
const SPLASH_MS: u64 = 30_000;

const TEXT_X: i32 = 68;

type Oled = Ssd1306<
    I2CInterface<I2c<'static, Blocking>>,
    DisplaySize128x64,
    BufferedGraphicsMode<DisplaySize128x64>,
>;

enum View {
    Selected,
    /// `ok` is false if none of the broadcasts went out.
    Sent { until: Instant, ok: bool },
    Received { from: [u8; 6], until: Instant },
    Splash,
    /// The panel is switched off.
    Off,
}

pub struct Display {
    oled: Oled,
    selected: Message,
    shown: Message,
    view: View,
    /// When the selection screen or the splash was last shown, for the timeouts.
    idle_since: Instant,
    /// Whether the panel is switched on.
    lit: bool,
    /// Position in the shown emoji's animation sequence, and when to take the next step.
    step: usize,
    next_step: Instant,
}

impl Display {
    /// Returns None if no display answers on the bus. Starts on the splash.
    pub fn new(i2c: I2c<'static, Blocking>, selected: Message) -> Option<Self> {
        let mut oled = Ssd1306::new(
            I2CDisplayInterface::new(i2c),
            DisplaySize128x64,
            DisplayRotation::Rotate0,
        )
        .into_buffered_graphics_mode();
        oled.init().ok()?;

        let now = Instant::now();
        let mut display = Self {
            oled,
            selected,
            shown: selected,
            view: View::Splash,
            idle_since: now,
            lit: true, // init() switches the panel on
            step: 0,
            next_step: now,
        };
        display.draw();
        Some(display)
    }

    /// The user cycled to a new message.
    pub fn show_selected(&mut self, message: Message) {
        self.selected = message;
        self.shown = message;
        self.view = View::Selected;
        self.idle_since = Instant::now();
        self.restart_animation();
        self.draw();
    }

    /// True while the screen is off or showing the splash.
    pub fn is_asleep(&self) -> bool {
        matches!(self.view, View::Splash | View::Off)
    }

    /// Switch on if needed, and show the selected message.
    pub fn wake(&mut self) {
        self.show_selected(self.selected);
    }

    /// The user sent the selected message. `ok` is false if no broadcast went out.
    pub fn show_sent(&mut self, ok: bool) {
        self.shown = self.selected;
        self.view = View::Sent { until: Instant::now() + Duration::from_millis(SENT_MS), ok };
        self.restart_animation();
        self.draw();
    }

    /// A message arrived from another board.
    pub fn show_received(&mut self, message: Message, from: [u8; 6]) {
        let now = Instant::now();
        self.shown = message;
        self.view = View::Received { from, until: now + Duration::from_millis(RECEIVED_MS) };
        self.restart_animation();
        self.draw();
    }

    fn restart_animation(&mut self) {
        self.step = 0;
        self.next_step = Instant::now() + Duration::from_millis(FRAME_MS);
    }

    /// Animate, and move on when a view times out. Call often.
    pub fn tick(&mut self) {
        let now = Instant::now();
        // Step the emoji's animation. Only redraw if something on screen changes.
        if !self.is_asleep() && now >= self.next_step {
            self.step += 1;
            self.next_step = now + Duration::from_millis(FRAME_MS);
            if self.shown.art().sequence.len() > 1 {
                self.draw();
            }
        }
        match &mut self.view {
            View::Selected => {
                if now - self.idle_since >= Duration::from_millis(IDLE_MS) {
                    self.show_splash();
                }
            }
            View::Splash => {
                if now - self.idle_since >= Duration::from_millis(SPLASH_MS) {
                    self.switch_off();
                }
            }
            View::Off => {}
            View::Sent { until, .. } => {
                if now >= *until {
                    self.show_selected(self.selected);
                }
            }
            View::Received { until, .. } => {
                // Back to the splash, not the menu: the receiver didn't choose anything.
                if now >= *until {
                    self.show_splash();
                }
            }
        }
    }

    /// Show the splash; it switches off after `SPLASH_MS`.
    fn show_splash(&mut self) {
        self.view = View::Splash;
        self.idle_since = Instant::now();
        self.draw();
    }

    fn switch_off(&mut self) {
        self.view = View::Off;
        if self.oled.set_display_on(false).is_err() {
            esp_println::println!("display: switching off failed");
        }
        self.lit = false;
    }

    /// Draw the current view, and switch the panel on if it's off.
    fn draw(&mut self) {
        match self.view {
            View::Off => return,
            View::Splash => self.draw_splash(),
            _ => self.draw_message(),
        }
        if self.oled.flush().is_err() {
            esp_println::println!("display: flush failed");
        }
        // Switch on only after the new frame is in, so the old one never flashes up.
        if !self.lit {
            if self.oled.set_display_on(true).is_err() {
                esp_println::println!("display: switching on failed");
            }
            self.lit = true;
        }
    }

    fn draw_message(&mut self) {
        let small = MonoTextStyle::new(&FONT_5X8, BinaryColor::On);
        let normal = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
        let bold = MonoTextStyle::new(&FONT_6X13_BOLD, BinaryColor::On);
        let message = self.shown;

        self.oled.clear_buffer();

        let anim = message.art();
        let frame = anim.sequence[self.step % anim.sequence.len()] as usize;
        let raw = ImageRaw::<BinaryColor>::new(&anim.frames[frame], emoji_art::SIZE);
        Image::new(&raw, Point::new(0, 0)).draw(&mut self.oled).ok();

        // Label, near the top of the right half.
        let mut y = 12;
        for line in message.label_lines() {
            Text::with_baseline(line, Point::new(TEXT_X, y), bold, Baseline::Top)
                .draw(&mut self.oled)
                .ok();
            y += 13;
        }

        match &self.view {
            View::Selected => {
                let mut pos = [0u8; 3];
                pos[0] = b'1' + message.index() as u8;
                pos[1] = b'/';
                pos[2] = b'0' + Message::ALL.len() as u8;
                let pos = core::str::from_utf8(&pos).unwrap_or("");
                Text::with_baseline(pos, Point::new(TEXT_X, 0), small, Baseline::Top)
                    .draw(&mut self.oled)
                    .ok();
                for (i, hint) in ["tap: next", "hold: send"].iter().enumerate() {
                    Text::with_baseline(hint, Point::new(TEXT_X, 46 + 9 * i as i32), small, Baseline::Top)
                        .draw(&mut self.oled)
                        .ok();
                }
            }
            View::Sent { ok, .. } => {
                let text = if *ok { "SENT!" } else { "FAILED" };
                Text::with_baseline(text, Point::new(TEXT_X, 46), normal, Baseline::Top)
                    .draw(&mut self.oled)
                    .ok();
            }
            View::Splash | View::Off => unreachable!("not drawn here"),
            View::Received { from, .. } => {
                // Last two bytes of the sender's MAC, enough to tell boards apart.
                let mut mac = [0u8; 5];
                hex_byte(from[4], &mut mac[0..2]);
                mac[2] = b':';
                hex_byte(from[5], &mut mac[3..5]);
                let mac = core::str::from_utf8(&mac).unwrap_or("");
                Text::with_baseline("from", Point::new(TEXT_X, 42), small, Baseline::Top)
                    .draw(&mut self.oled)
                    .ok();
                Text::with_baseline(mac, Point::new(TEXT_X, 52), normal, Baseline::Top)
                    .draw(&mut self.oled)
                    .ok();
            }
        }
    }
}

impl Display {
    /// "Elf Pager" over the Robotics Centre logo, both centred.
    fn draw_splash(&mut self) {
        let title = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);
        self.oled.clear_buffer();

        // "Elf Pager" is 9 characters of 10 px.
        Text::with_baseline("Elf Pager", Point::new((128 - 90) / 2, 6), title, Baseline::Top)
            .draw(&mut self.oled)
            .ok();

        let raw = ImageRaw::<BinaryColor>::new(&splash_art::LOGO, splash_art::LOGO_WIDTH);
        // Centred in the space below the 26 px title.
        let x = (128 - splash_art::LOGO_WIDTH as i32) / 2;
        let y = 26 + (64 - 26 - splash_art::LOGO_HEIGHT as i32) / 2;
        Image::new(&raw, Point::new(x, y)).draw(&mut self.oled).ok();
    }
}

fn hex_byte(b: u8, out: &mut [u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out[0] = HEX[(b >> 4) as usize];
    out[1] = HEX[(b & 0xf) as usize];
}
