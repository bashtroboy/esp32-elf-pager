//! Piezo buzzer: a stub for now.
//!
//! Each message has a short tune below. `play` only logs it; nothing drives a pin yet.
//!
//! To finish this:
//! 1. Wire a passive piezo between a free GPIO and GND (with ~100 Ω in series), and pick the
//!    pin per board in `main.rs`.
//! 2. Drive it with the LEDC peripheral (`esp_hal::ledc`): set the timer frequency to each
//!    note's pitch at 50% duty, and duty 0 for rests.
//! 3. Play from the main loop without blocking, like `Leds` does, so the radio keeps
//!    listening while a tune plays.

use crate::message::Message;
use esp_println::println;

/// One note: pitch in Hz (0 = rest) and length in milliseconds.
#[derive(Clone, Copy)]
pub struct Note {
    #[allow(dead_code)] // read once the buzzer is implemented
    pub hz: u16,
    pub ms: u16,
}

const fn n(hz: u16, ms: u16) -> Note {
    Note { hz, ms }
}

// Pitches, in Hz.
const C5: u16 = 523;
const D5: u16 = 587;
const E5: u16 = 659;
const F5: u16 = 698;
const G5: u16 = 784;
const A5: u16 = 880;
const C6: u16 = 1047;
const REST: u16 = 0;

// Placeholder tunes: replace them with whatever you like.
const THUMBS_UP: &[Note] = &[n(G5, 120), n(C6, 240)];
const SMILEY: &[Note] = &[n(E5, 100), n(G5, 100), n(E5, 100), n(C6, 200)];
const ROCKET: &[Note] = &[n(C5, 80), n(E5, 80), n(G5, 80), n(C6, 80), n(REST, 40), n(C6, 300)];
const PARTY_PARROT: &[Note] = &[n(F5, 120), n(A5, 120), n(F5, 120), n(A5, 120), n(C6, 240)];
const CELEBRATE: &[Note] =
    &[n(C5, 100), n(D5, 100), n(E5, 100), n(G5, 100), n(REST, 60), n(E5, 100), n(G5, 400)];
const DRONE: &[Note] = &[n(G5, 100), n(REST, 40), n(G5, 100), n(C6, 350)];
const QR_CODE: &[Note] = &[n(C6, 80), n(REST, 40), n(C6, 80)];

pub fn tune(message: Message) -> &'static [Note] {
    match message {
        Message::ThumbsUp => THUMBS_UP,
        Message::Smiley => SMILEY,
        Message::Rocket => ROCKET,
        Message::PartyParrot => PARTY_PARROT,
        Message::Celebrate => CELEBRATE,
        Message::Drone => DRONE,
        Message::QrCode => QR_CODE,
    }
}

pub struct Buzzer;

impl Buzzer {
    pub fn new() -> Self {
        Buzzer
    }

    /// Start playing the message's tune. Stub: logs the tune instead of playing it.
    pub fn play(&mut self, message: Message) {
        let notes = tune(message);
        let total: u32 = notes.iter().map(|note| note.ms as u32).sum();
        println!(
            "buzzer: (stub) would play {} notes, {} ms, for {}",
            notes.len(),
            total,
            message.name()
        );
    }

    /// Advance a playing tune. Call often. Stub: does nothing yet.
    pub fn tick(&mut self) {}
}
