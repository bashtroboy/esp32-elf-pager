//! The messages a board can send, and how they're encoded on the air.

use crate::emoji_art;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    ThumbsUp,
    Smiley,
    Rocket,
    PartyParrot,
    Celebrate,
    /// Shown with the label "Let's go!".
    Drone,
}

impl Message {
    pub const ALL: [Message; 6] = [
        Message::ThumbsUp,
        Message::Smiley,
        Message::Rocket,
        Message::PartyParrot,
        Message::Celebrate,
        Message::Drone,
    ];

    /// Position in the cycle, counting from 0.
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn next(self) -> Message {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn from_index(i: u8) -> Option<Message> {
        Self::ALL.get(i as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Message::ThumbsUp => "thumbs up",
            Message::Smiley => "smiley",
            Message::Rocket => "rocket",
            Message::PartyParrot => "party parrot",
            Message::Celebrate => "celebrate",
            Message::Drone => "drone (let's go!)",
        }
    }

    /// The name split to fit beside the emoji on a 128x64 screen.
    #[allow(dead_code)] // only used on boards with a screen
    pub fn label_lines(self) -> &'static [&'static str] {
        match self {
            Message::ThumbsUp => &["THUMBS", "UP"],
            Message::Smiley => &["SMILEY"],
            Message::Rocket => &["ROCKET"],
            Message::PartyParrot => &["PARTY", "PARROT"],
            Message::Celebrate => &["CELEBRATE"],
            Message::Drone => &["LET'S", "GO!"],
        }
    }

    /// 64x64 one-bit bitmap, row-major, MSB first.
    #[allow(dead_code)] // only used on boards with a screen
    pub fn art(self) -> &'static [u8] {
        match self {
            Message::ThumbsUp => &emoji_art::THUMBS_UP,
            Message::Smiley => &emoji_art::SMILEY,
            Message::Rocket => &emoji_art::ROCKET,
            Message::PartyParrot => &emoji_art::PARTY_PARROT,
            Message::Celebrate => &emoji_art::CELEBRATE,
            Message::Drone => &emoji_art::DRONE,
        }
    }
}

/// Identifies our packets so other ESP-NOW traffic is ignored. The last character is the
/// format version: change it if the packet layout changes, so old and new firmware don't
/// misread each other.
const MAGIC: &[u8; 8] = b"ESPPING2";

/// Packet: MAGIC (8 bytes) + nonce (u32, little-endian) + message index (u8).
/// The nonce is random per send, so receivers can drop the repeats of a send they've
/// already shown.
pub const PACKET_LEN: usize = MAGIC.len() + 4 + 1;

pub fn encode(message: Message, nonce: u32) -> [u8; PACKET_LEN] {
    let mut packet = [0u8; PACKET_LEN];
    packet[..8].copy_from_slice(MAGIC);
    packet[8..12].copy_from_slice(&nonce.to_le_bytes());
    packet[12] = message.index() as u8;
    packet
}

/// Returns (message, nonce), or None if the packet isn't one of ours.
pub fn decode(data: &[u8]) -> Option<(Message, u32)> {
    if data.len() != PACKET_LEN || &data[..8] != MAGIC {
        return None;
    }
    let nonce = u32::from_le_bytes(data[8..12].try_into().ok()?);
    Some((Message::from_index(data[12])?, nonce))
}
