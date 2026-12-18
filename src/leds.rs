//! Non-blocking LED patterns, so the main loop keeps listening while they run.

use esp_hal::gpio::Output;
use esp_hal::time::{Duration, Instant};

/// Received message: very fast blink for this long.
const FAST_BLINK_MS: u64 = 5_000;
const FAST_HALF_PERIOD_MS: u64 = 40;
/// Selection feedback: one pulse per position in the cycle.
const PULSE_ON_MS: u64 = 150;
const PULSE_OFF_MS: u64 = 200;
/// Sent confirmation: one solid flash.
const SOLID_MS: u64 = 600;

enum Pattern {
    Off,
    /// Alternate the LEDs until `until`.
    FastBlink { until: Instant, next: Instant },
    /// Count out `edges / 2` pulses.
    Pulses { edges: u32, next: Instant },
    Solid { until: Instant },
}

pub struct Leds<'d> {
    a: Output<'d>,
    b: Option<Output<'d>>,
    pattern: Pattern,
}

impl<'d> Leds<'d> {
    /// `b` is optional: with one LED, patterns run on `a` alone.
    pub fn new(a: Output<'d>, b: Option<Output<'d>>) -> Self {
        let mut leds = Self { a, b, pattern: Pattern::Off };
        leds.set(false, false);
        leds
    }

    /// Flash very fast for 5 seconds (a message arrived).
    pub fn fast_blink(&mut self) {
        let now = Instant::now();
        self.set(true, false);
        self.pattern = Pattern::FastBlink {
            until: now + Duration::from_millis(FAST_BLINK_MS),
            next: now + Duration::from_millis(FAST_HALF_PERIOD_MS),
        };
    }

    /// Pulse `count` times (which message is selected).
    pub fn pulses(&mut self, count: u32) {
        self.set(false, false);
        self.pattern = Pattern::Pulses { edges: count * 2, next: Instant::now() };
    }

    /// One solid flash (a message was sent).
    pub fn solid(&mut self) {
        self.set(true, true);
        self.pattern = Pattern::Solid { until: Instant::now() + Duration::from_millis(SOLID_MS) };
    }

    /// Advance the current pattern. Call often.
    pub fn tick(&mut self) {
        let now = Instant::now();
        match self.pattern {
            Pattern::Off => {}
            Pattern::FastBlink { until, next } => {
                if now >= until {
                    self.off();
                } else if now >= next {
                    self.a.toggle();
                    if let Some(b) = &mut self.b {
                        b.toggle();
                    }
                    self.pattern = Pattern::FastBlink {
                        until,
                        next: next + Duration::from_millis(FAST_HALF_PERIOD_MS),
                    };
                }
            }
            Pattern::Pulses { edges, next } => {
                if now >= next {
                    if edges == 0 {
                        self.off();
                        return;
                    }
                    let turning_on = edges % 2 == 0;
                    self.set(turning_on, turning_on);
                    let wait = if turning_on { PULSE_ON_MS } else { PULSE_OFF_MS };
                    self.pattern = Pattern::Pulses {
                        edges: edges - 1,
                        next: now + Duration::from_millis(wait),
                    };
                }
            }
            Pattern::Solid { until } => {
                if now >= until {
                    self.off();
                }
            }
        }
    }

    fn off(&mut self) {
        self.set(false, false);
        self.pattern = Pattern::Off;
    }

    fn set(&mut self, a: bool, b: bool) {
        self.a.set_level(a.into());
        if let Some(led) = &mut self.b {
            led.set_level(b.into());
        }
    }
}
