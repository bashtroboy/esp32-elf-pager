//! LoRa on the Heltec boards' Semtech SX1262, alongside ESP-NOW.
//!
//! A small blocking driver for just what the pager needs: one fixed channel, broadcast
//! send, and continuous receive. Nothing blocks for long: `send` queues a packet and
//! `poll`, called from the main loop, starts transmissions, waits out the gaps between
//! repeats, and picks up received packets.
//!
//! Commands, registers and the errata fixes follow the SX1261/2 datasheet (rev 2.1),
//! sections 13 and 15. The wiring and the 1.8 V TCXO come from Heltec's schematics, as
//! used by the Meshtastic firmware's heltec_v3 and heltec_v4 variants.
//!
//! The V4 adds a front-end module (FEM: power amplifier and LNA) between the SX1262 and the
//! antenna. `Fem` powers it and switches it between transmit and receive.

use esp_hal::Blocking;
use esp_hal::gpio::{Input, Output};
use esp_hal::spi::master::Spi;
use esp_hal::time::{Duration, Instant};
use esp_println::println;

/// Centre frequency. 915 MHz is inside the 902-928 MHz ISM band used in Canada and the US.
/// Boards sold for 868 MHz (Europe) need 868_000_000 here and `CALIBRATE_IMAGE_868`.
const FREQUENCY_HZ: u64 = 915_000_000;
/// CalibrateImage band for 902-928 MHz (datasheet table 9-2).
const CALIBRATE_IMAGE: [u8; 2] = [0xE1, 0xE9];
#[allow(dead_code)]
const CALIBRATE_IMAGE_868: [u8; 2] = [0xD7, 0xDB];

/// Spreading factor 9, 125 kHz, coding rate 4/5: a 19-byte packet takes about 185 ms on
/// air, well under the 400 ms per-transmission limit in the 902-928 MHz band.
const SPREADING_FACTOR: u8 = 9;
const BANDWIDTH_125_KHZ: u8 = 0x04;
const CODING_RATE_4_5: u8 = 0x01;
const PREAMBLE_SYMBOLS: u16 = 8;
/// The "private network" sync word (SX127x 0x12), not LoRaWAN's or Meshtastic's, so
/// those networks' packets are filtered out by the radio.
const SYNC_WORD: [u8; 2] = [0x14, 0x24];

/// SX1262 output power in dBm. On the V4 the FEM amplifies this further.
#[cfg(feature = "heltec-v3")]
const TX_POWER_DBM: i8 = 14;
#[cfg(feature = "heltec-v4")]
const TX_POWER_DBM: i8 = 5;

/// Each send goes out this many times; LoRa broadcasts aren't acknowledged either.
const REPEATS: u32 = 2;
/// Gap before a repeat: a base plus a per-send random part, so two boards sending at once
/// don't collide on every repeat.
const REPEAT_GAP_MS: u64 = 60;
const REPEAT_JITTER_MS: u32 = 200;
/// Give up on a transmission that hasn't finished after this long.
const TX_TIMEOUT_MS: u64 = 1_000;
/// Longest wait for the radio's BUSY line. Calibration, the slowest step, takes ~3.5 ms.
const BUSY_TIMEOUT_MS: u64 = 50;

/// Longest packet accepted. Ours are 19 bytes.
pub const MAX_PACKET: usize = 32;

// Commands (datasheet section 13).
const SET_STANDBY: u8 = 0x80;
const SET_RX: u8 = 0x82;
const SET_TX: u8 = 0x83;
const SET_RF_FREQUENCY: u8 = 0x86;
const SET_PACKET_TYPE: u8 = 0x8A;
const SET_MODULATION_PARAMS: u8 = 0x8B;
const SET_PACKET_PARAMS: u8 = 0x8C;
const SET_TX_PARAMS: u8 = 0x8E;
const SET_BUFFER_BASE_ADDRESS: u8 = 0x8F;
const SET_PA_CONFIG: u8 = 0x95;
const SET_REGULATOR_MODE: u8 = 0x96;
const SET_DIO3_AS_TCXO_CTRL: u8 = 0x97;
const CALIBRATE_IMAGE_CMD: u8 = 0x98;
const CALIBRATE: u8 = 0x89;
const SET_DIO2_AS_RF_SWITCH_CTRL: u8 = 0x9D;
const SET_DIO_IRQ_PARAMS: u8 = 0x08;
const CLEAR_IRQ_STATUS: u8 = 0x02;
const CLEAR_DEVICE_ERRORS: u8 = 0x07;
const GET_IRQ_STATUS: u8 = 0x12;
const GET_RX_BUFFER_STATUS: u8 = 0x13;
const GET_PACKET_STATUS: u8 = 0x14;
const WRITE_REGISTER: u8 = 0x0D;
const READ_REGISTER: u8 = 0x1D;
const WRITE_BUFFER: u8 = 0x0E;
const READ_BUFFER: u8 = 0x1E;

// Registers.
const REG_SYNC_WORD: u16 = 0x0740;
const REG_IQ_POLARITY: u16 = 0x0736;
const REG_TX_MODULATION: u16 = 0x0889;
const REG_TX_CLAMP: u16 = 0x08D8;
const REG_OCP: u16 = 0x08E7;

// Interrupts.
const IRQ_TX_DONE: u16 = 1 << 0;
const IRQ_RX_DONE: u16 = 1 << 1;
const IRQ_HEADER_ERR: u16 = 1 << 5;
const IRQ_CRC_ERR: u16 = 1 << 6;
const IRQ_TIMEOUT: u16 = 1 << 9;
const IRQ_ALL: u16 = 0x03FF;

#[derive(Debug)]
pub enum Error {
    /// The radio's BUSY line stayed high.
    Busy,
    Spi,
    /// Nothing that looks like an SX1262 answered.
    NotFound,
}

/// The V4's front-end module. `power` and `enable` stay high; `tx` selects the transmit
/// path (high) or the receive LNA (low). It's GPIO46 (CPS) on a V4.2's GC1109 and GPIO5
/// (CTX) on a V4.3's KCT8103L; both want high to transmit and low to receive.
pub struct Fem<'d> {
    /// Held, never changed: keeping them here keeps the pins driven high.
    #[allow(dead_code)]
    pub power: Output<'d>,
    #[allow(dead_code)]
    pub enable: Output<'d>,
    pub tx: Output<'d>,
}

/// A packet that arrived, with its signal strength (dBm) and signal-to-noise ratio (dB).
pub struct Received {
    data: [u8; MAX_PACKET],
    len: usize,
    pub rssi: i16,
    pub snr: i8,
}

impl Received {
    pub fn data(&self) -> &[u8] {
        &self.data[..self.len]
    }
}

enum State {
    Receiving,
    Transmitting { since: Instant },
}

struct Queued {
    packet: [u8; MAX_PACKET],
    len: usize,
    /// Transmissions still to start.
    left: u32,
    /// When the next one may start.
    at: Instant,
    gap: Duration,
}

pub struct Lora<'d> {
    spi: Spi<'d, Blocking>,
    cs: Output<'d>,
    reset: Output<'d>,
    busy: Input<'d>,
    dio1: Input<'d>,
    fem: Option<Fem<'d>>,
    state: State,
    queued: Option<Queued>,
}

impl<'d> Lora<'d> {
    /// Reset and configure the radio, and start listening.
    pub fn new(
        spi: Spi<'d, Blocking>,
        cs: Output<'d>,
        reset: Output<'d>,
        busy: Input<'d>,
        dio1: Input<'d>,
        fem: Option<Fem<'d>>,
    ) -> Result<Self, Error> {
        let mut lora = Self {
            spi,
            cs,
            reset,
            busy,
            dio1,
            fem,
            state: State::Receiving,
            queued: None,
        };
        lora.init()?;
        lora.start_rx()?;
        Ok(lora)
    }

    fn init(&mut self) -> Result<(), Error> {
        self.cs.set_high();
        self.reset.set_low();
        wait(Duration::from_millis(2));
        self.reset.set_high();
        wait(Duration::from_millis(10));

        self.command(&[SET_STANDBY, 0x00])?; // STDBY_RC
        // The sync word register resets to 0x1424; anything else means no SX1262 here.
        if self.read_register(REG_SYNC_WORD)? != 0x14 || self.read_register(REG_SYNC_WORD + 1)? != 0x24 {
            return Err(Error::NotFound);
        }

        // The TCXO is powered from DIO3 at 1.8 V; allow it 5 ms to start (units of 15.625 us).
        self.command(&[SET_DIO3_AS_TCXO_CTRL, 0x02, 0x00, 0x01, 0x40])?;
        // Recalibrate everything now the TCXO is the clock, and clear the start-up error
        // the chip flags while the TCXO wasn't yet enabled.
        self.command(&[CALIBRATE, 0x7F])?;
        self.command(&[CLEAR_DEVICE_ERRORS, 0x00, 0x00])?;
        self.command(&[SET_REGULATOR_MODE, 0x01])?; // DC-DC
        self.command(&[SET_DIO2_AS_RF_SWITCH_CTRL, 0x01])?;
        self.command(&[SET_PACKET_TYPE, 0x01])?; // LoRa

        let f = ((FREQUENCY_HZ << 25) / 32_000_000) as u32;
        let f = f.to_be_bytes();
        self.command(&[SET_RF_FREQUENCY, f[0], f[1], f[2], f[3]])?;
        self.command(&[CALIBRATE_IMAGE_CMD, CALIBRATE_IMAGE[0], CALIBRATE_IMAGE[1]])?;

        // PA set up for the SX1262's high-power path; SetTxParams then picks the level.
        self.command(&[SET_PA_CONFIG, 0x04, 0x07, 0x00, 0x01])?;
        self.write_register(REG_OCP, &[0x38])?; // 140 mA current limit
        self.command(&[SET_TX_PARAMS, TX_POWER_DBM as u8, 0x04])?; // 200 us ramp
        // Errata 15.2: better tolerance of antenna mismatch.
        self.update_register(REG_TX_CLAMP, |v| v | 0x1E)?;

        self.command(&[SET_BUFFER_BASE_ADDRESS, 0x00, 0x00])?;
        // Low data rate optimisation is off: it's only needed for symbols over 16 ms.
        self.command(&[SET_MODULATION_PARAMS, SPREADING_FACTOR, BANDWIDTH_125_KHZ, CODING_RATE_4_5, 0x00])?;
        // Errata 15.1: for any bandwidth but 500 kHz, set bit 2.
        self.update_register(REG_TX_MODULATION, |v| v | 0x04)?;
        self.set_packet_params(0xFF)?;
        // Errata 15.4: with standard IQ, set bit 2.
        self.update_register(REG_IQ_POLARITY, |v| v | 0x04)?;
        self.write_register(REG_SYNC_WORD, &SYNC_WORD)?;

        let mask = (IRQ_TX_DONE | IRQ_RX_DONE | IRQ_HEADER_ERR | IRQ_CRC_ERR | IRQ_TIMEOUT).to_be_bytes();
        // Every interrupt we care about raises DIO1.
        self.command(&[SET_DIO_IRQ_PARAMS, mask[0], mask[1], mask[0], mask[1], 0, 0, 0, 0])?;
        self.clear_irq()
    }

    /// Queue `packet` to go out `REPEATS` times. `jitter` (any random number) spreads out
    /// the repeats. A send that's still going out is replaced.
    pub fn send(&mut self, packet: &[u8], jitter: u32) {
        let len = packet.len().min(MAX_PACKET);
        let mut buf = [0u8; MAX_PACKET];
        buf[..len].copy_from_slice(&packet[..len]);
        let gap = Duration::from_millis(REPEAT_GAP_MS + (jitter % REPEAT_JITTER_MS) as u64);
        self.queued = Some(Queued { packet: buf, len, left: REPEATS, at: Instant::now(), gap });
        // Start the first one now if the radio is free.
        self.poll_tx();
    }

    /// Advance sending, and return a packet if one arrived. Call often.
    pub fn poll(&mut self) -> Option<Received> {
        let received = match self.poll_inner() {
            Ok(r) => r,
            Err(e) => {
                println!("lora: {:?}; restarting receive", e);
                self.state = State::Receiving;
                self.start_rx().ok();
                None
            }
        };
        self.poll_tx();
        received
    }

    fn poll_inner(&mut self) -> Result<Option<Received>, Error> {
        match self.state {
            State::Transmitting { since } => {
                let timed_out = since.elapsed() >= Duration::from_millis(TX_TIMEOUT_MS);
                if !self.dio1.is_high() && !timed_out {
                    return Ok(None);
                }
                let irq = self.irq_status()?;
                self.clear_irq()?;
                if irq & IRQ_TX_DONE == 0 {
                    println!("lora: transmit didn't finish (irq {:04x})", irq);
                }
                self.state = State::Receiving;
                self.start_rx()?;
                Ok(None)
            }
            State::Receiving => {
                if !self.dio1.is_high() {
                    return Ok(None);
                }
                let irq = self.irq_status()?;
                self.clear_irq()?;
                if irq & IRQ_RX_DONE == 0 || irq & (IRQ_CRC_ERR | IRQ_HEADER_ERR) != 0 {
                    return Ok(None); // a damaged packet, or noise that looked like one
                }
                // [status, payload length, start offset]
                let mut status = [0u8; 2];
                self.read(&[GET_RX_BUFFER_STATUS], &mut status)?;
                let (len, start) = (status[0] as usize, status[1]);
                if len > MAX_PACKET {
                    return Ok(None); // not ours
                }
                let mut data = [0u8; MAX_PACKET];
                self.read(&[READ_BUFFER, start], &mut data[..len])?;
                // [rssi * -2, snr * 4, signal rssi * -2]
                let mut pkt = [0u8; 3];
                self.read(&[GET_PACKET_STATUS], &mut pkt)?;
                Ok(Some(Received { data, len, rssi: -(pkt[0] as i16) / 2, snr: (pkt[1] as i8) / 4 }))
            }
        }
    }

    /// Start the next queued transmission if it's due and the radio is free.
    fn poll_tx(&mut self) {
        if !matches!(self.state, State::Receiving) {
            return;
        }
        let Some(q) = &mut self.queued else { return };
        if Instant::now() < q.at {
            return;
        }
        let (packet, len) = (q.packet, q.len);
        q.left -= 1;
        q.at = Instant::now() + q.gap;
        if q.left == 0 {
            self.queued = None;
        }
        if let Err(e) = self.transmit(&packet[..len]) {
            println!("lora: couldn't start transmit: {:?}", e);
            self.state = State::Receiving;
            self.start_rx().ok();
        }
    }

    fn transmit(&mut self, packet: &[u8]) -> Result<(), Error> {
        self.command(&[SET_STANDBY, 0x00])?;
        self.set_packet_params(packet.len() as u8)?;
        self.write_buffer(packet)?;
        self.clear_irq()?;
        if let Some(fem) = &mut self.fem {
            fem.tx.set_high();
        }
        // Timeout in units of 15.625 us: 64_000 = 1 s.
        self.command(&[SET_TX, 0x00, 0xFA, 0x00])?;
        self.state = State::Transmitting { since: Instant::now() };
        Ok(())
    }

    fn start_rx(&mut self) -> Result<(), Error> {
        if let Some(fem) = &mut self.fem {
            fem.tx.set_low();
        }
        self.set_packet_params(0xFF)?;
        self.clear_irq()?;
        self.command(&[SET_RX, 0xFF, 0xFF, 0xFF]) // continuous
    }

    fn set_packet_params(&mut self, len: u8) -> Result<(), Error> {
        let pre = PREAMBLE_SYMBOLS.to_be_bytes();
        // Explicit header, CRC on, standard IQ.
        self.command(&[SET_PACKET_PARAMS, pre[0], pre[1], 0x00, len, 0x01, 0x00])
    }

    fn irq_status(&mut self) -> Result<u16, Error> {
        let mut irq = [0u8; 2];
        self.read(&[GET_IRQ_STATUS], &mut irq)?;
        Ok(u16::from_be_bytes(irq))
    }

    fn clear_irq(&mut self) -> Result<(), Error> {
        let all = IRQ_ALL.to_be_bytes();
        self.command(&[CLEAR_IRQ_STATUS, all[0], all[1]])
    }

    // ----- SPI -----

    fn wait_busy(&mut self) -> Result<(), Error> {
        let start = Instant::now();
        while self.busy.is_high() {
            if start.elapsed() >= Duration::from_millis(BUSY_TIMEOUT_MS) {
                return Err(Error::Busy);
            }
        }
        Ok(())
    }

    /// One transaction: wait for the radio, select it, run `f`, deselect.
    fn transaction(&mut self, f: impl FnOnce(&mut Spi<'d, Blocking>) -> Result<(), esp_hal::spi::Error>) -> Result<(), Error> {
        self.wait_busy()?;
        self.cs.set_low();
        let result = f(&mut self.spi);
        self.cs.set_high();
        result.map_err(|_| Error::Spi)
    }

    fn command(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.transaction(|spi| spi.write(bytes))
    }

    /// Send `header`, skip the status byte the radio returns next, then read `out`.
    fn read(&mut self, header: &[u8], out: &mut [u8]) -> Result<(), Error> {
        self.transaction(|spi| {
            spi.write(header)?;
            spi.read(&mut [0u8])?;
            spi.read(out)
        })
    }

    fn read_register(&mut self, addr: u16) -> Result<u8, Error> {
        let a = addr.to_be_bytes();
        let mut v = [0u8];
        self.read(&[READ_REGISTER, a[0], a[1]], &mut v)?;
        Ok(v[0])
    }

    fn write_register(&mut self, addr: u16, data: &[u8]) -> Result<(), Error> {
        let a = addr.to_be_bytes();
        self.transaction(|spi| {
            spi.write(&[WRITE_REGISTER, a[0], a[1]])?;
            spi.write(data)
        })
    }

    fn update_register(&mut self, addr: u16, f: impl FnOnce(u8) -> u8) -> Result<(), Error> {
        let v = self.read_register(addr)?;
        self.write_register(addr, &[f(v)])
    }

    fn write_buffer(&mut self, data: &[u8]) -> Result<(), Error> {
        self.transaction(|spi| {
            spi.write(&[WRITE_BUFFER, 0x00])?;
            spi.write(data)
        })
    }
}

fn wait(d: Duration) {
    let start = Instant::now();
    while start.elapsed() < d {}
}
