//! 128x64 SSD1306 OLED: shows the selected message, sends, and received messages.
//!
//! Layout: the 64x64 emoji fills the left half; text goes on the right.
//!
//! The drone hovers: it drifts gently up and down whenever it's on screen.
//!
//! The screen starts on the "Elf Pager" splash, and returns to it after `IDLE_MS` with
//! nothing happening.
//! The splash shifts a few pixels every minute so a static image doesn't burn into the OLED.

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
/// The received emoji bobs up and down this often.
const BOUNCE_MS: u64 = 150;
/// The drone moves to its next hover height this often.
const HOVER_MS: u64 = 200;
/// Vertical offsets the drone cycles through while hovering.
const HOVER_OFFSETS: [i32; 4] = [0, -1, -2, -1];
/// The selection screen gives way to the splash after this long without activity.
const IDLE_MS: u64 = 30_000;
/// The splash moves to its next position this often.
const SPLASH_SHIFT_MS: u64 = 60_000;
/// Small offsets the splash cycles through, to spread OLED wear.
const SPLASH_OFFSETS: [(i32, i32); 5] = [(0, 0), (2, 1), (-2, 2), (1, -2), (-1, -1)];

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
    Received { from: [u8; 6], until: Instant, next_bounce: Instant, up: bool },
    Splash { next_shift: Instant, position: usize },
}

pub struct Display {
    oled: Oled,
    selected: Message,
    shown: Message,
    view: View,
    /// When the selection screen was last shown, for the idle timeout.
    idle_since: Instant,
    /// Index into `HOVER_OFFSETS`, and when to move to the next one.
    hover: usize,
    next_hover: Instant,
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
        let view = View::Splash { next_shift: now + Duration::from_millis(SPLASH_SHIFT_MS), position: 0 };
        let mut display =
            Self { oled, selected, shown: selected, view, idle_since: now, hover: 0, next_hover: now };
        display.draw();
        Some(display)
    }

    /// The user cycled to a new message.
    pub fn show_selected(&mut self, message: Message) {
        self.selected = message;
        self.shown = message;
        self.view = View::Selected;
        self.idle_since = Instant::now();
        self.draw();
    }

    /// True while the splash is showing.
    pub fn is_asleep(&self) -> bool {
        matches!(self.view, View::Splash { .. })
    }

    /// Leave the splash and show the selected message again.
    pub fn wake(&mut self) {
        self.show_selected(self.selected);
    }

    /// The user sent the selected message. `ok` is false if no broadcast went out.
    pub fn show_sent(&mut self, ok: bool) {
        self.shown = self.selected;
        self.view = View::Sent { until: Instant::now() + Duration::from_millis(SENT_MS), ok };
        self.draw();
    }

    /// A message arrived from another board.
    pub fn show_received(&mut self, message: Message, from: [u8; 6]) {
        let now = Instant::now();
        self.shown = message;
        self.view = View::Received {
            from,
            until: now + Duration::from_millis(RECEIVED_MS),
            next_bounce: now + Duration::from_millis(BOUNCE_MS),
            up: false,
        };
        self.draw();
    }

    /// Animate, and return to the selection screen when a view times out. Call often.
    pub fn tick(&mut self) {
        let now = Instant::now();
        // The drone hovers on the selection and sent screens. The received screen has its own
        // bounce, and the splash doesn't show it.
        if self.shown == Message::Drone
            && matches!(self.view, View::Selected | View::Sent { .. })
            && now >= self.next_hover
        {
            self.hover = (self.hover + 1) % HOVER_OFFSETS.len();
            self.next_hover = now + Duration::from_millis(HOVER_MS);
            self.draw();
        }
        match &mut self.view {
            View::Selected => {
                if now - self.idle_since >= Duration::from_millis(IDLE_MS) {
                    self.view = View::Splash {
                        next_shift: now + Duration::from_millis(SPLASH_SHIFT_MS),
                        position: 0,
                    };
                    self.draw();
                }
            }
            View::Splash { next_shift, position } => {
                if now >= *next_shift {
                    *position = (*position + 1) % SPLASH_OFFSETS.len();
                    *next_shift += Duration::from_millis(SPLASH_SHIFT_MS);
                    self.draw();
                }
            }
            View::Sent { until, .. } => {
                if now >= *until {
                    self.show_selected(self.selected);
                }
            }
            View::Received { until, next_bounce, up, .. } => {
                if now >= *until {
                    self.show_selected(self.selected);
                } else if now >= *next_bounce {
                    *up = !*up;
                    *next_bounce += Duration::from_millis(BOUNCE_MS);
                    self.draw();
                }
            }
        }
    }

    fn draw(&mut self) {
        if let View::Splash { position, .. } = self.view {
            return self.draw_splash(SPLASH_OFFSETS[position]);
        }
        let small = MonoTextStyle::new(&FONT_5X8, BinaryColor::On);
        let normal = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
        let bold = MonoTextStyle::new(&FONT_6X13_BOLD, BinaryColor::On);
        let message = self.shown;

        self.oled.clear_buffer();

        let emoji_y = match self.view {
            View::Received { up: true, .. } => -3,
            View::Received { .. } => 0,
            _ if message == Message::Drone => HOVER_OFFSETS[self.hover],
            _ => 0,
        };
        let raw = ImageRaw::<BinaryColor>::new(message.art(), emoji_art::SIZE);
        Image::new(&raw, Point::new(0, emoji_y)).draw(&mut self.oled).ok();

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
            View::Splash { .. } => unreachable!("drawn by draw_splash"),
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

        if self.oled.flush().is_err() {
            esp_println::println!("display: flush failed");
        }
    }
}

impl Display {
    /// "Elf Pager" over the Robotics Centre logo, both centred.
    fn draw_splash(&mut self, (dx, dy): (i32, i32)) {
        let title = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);
        self.oled.clear_buffer();

        // "Elf Pager" is 9 characters of 10 px.
        Text::with_baseline("Elf Pager", Point::new((128 - 90) / 2 + dx, 6 + dy), title, Baseline::Top)
            .draw(&mut self.oled)
            .ok();

        let raw = ImageRaw::<BinaryColor>::new(&splash_art::LOGO, splash_art::LOGO_WIDTH);
        // Centred in the space below the 26 px title.
        let x = (128 - splash_art::LOGO_WIDTH as i32) / 2;
        let y = 26 + (64 - 26 - splash_art::LOGO_HEIGHT as i32) / 2;
        Image::new(&raw, Point::new(x + dx, y + dy)).draw(&mut self.oled).ok();

        if self.oled.flush().is_err() {
            esp_println::println!("display: flush failed");
        }
    }
}

fn hex_byte(b: u8, out: &mut [u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out[0] = HEX[(b >> 4) as usize];
    out[1] = HEX[(b & 0xf) as usize];
}
