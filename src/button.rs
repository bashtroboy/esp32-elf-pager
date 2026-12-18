//! Debounced push button that reports short presses and long presses.
//!
//! A short press is reported when the button is released. A long press is reported as soon
//! as the button has been held for `LONG_PRESS_MS`, without waiting for the release, so the
//! user gets feedback while still holding it.

use esp_hal::gpio::Input;
use esp_hal::time::{Duration, Instant};

const DEBOUNCE_MS: u64 = 30;
const LONG_PRESS_MS: u64 = 800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Short,
    Long,
}

pub struct Button<'d> {
    pin: Input<'d>,
    /// Debounced state: true while held.
    held: bool,
    /// Raw reading that differs from `held`, and when it was first seen.
    pending_since: Option<Instant>,
    /// When the current press started.
    pressed_at: Instant,
    /// The current press has already been reported as long.
    long_reported: bool,
}

impl<'d> Button<'d> {
    /// `pin` must read low while pressed (button to GND, with a pull-up).
    pub fn new(pin: Input<'d>) -> Self {
        Self {
            pin,
            held: false,
            pending_since: None,
            pressed_at: Instant::now(),
            long_reported: false,
        }
    }

    /// Call often (every 10 ms or so).
    pub fn poll(&mut self) -> Option<Press> {
        let now = Instant::now();
        let raw = self.pin.is_low();

        if raw == self.held {
            self.pending_since = None;
        } else {
            let since = *self.pending_since.get_or_insert(now);
            if now - since >= Duration::from_millis(DEBOUNCE_MS) {
                self.pending_since = None;
                self.held = raw;
                if raw {
                    self.pressed_at = now;
                    self.long_reported = false;
                } else if !self.long_reported {
                    return Some(Press::Short);
                }
            }
        }

        if self.held
            && !self.long_reported
            && now - self.pressed_at >= Duration::from_millis(LONG_PRESS_MS)
        {
            self.long_reported = true;
            return Some(Press::Long);
        }
        None
    }
}
