# esp32-elf-pager

Bare-metal Rust (`esp-hal`, `no_std`) firmware for sending emoji between ESP32
boards over the radio. Pick a message with the button, hold the button to send it,
and every board in range running this firmware shows it.

## Using it

All controls are on the **BOOT** button (labelled **PRG** on the Heltec), which is GPIO0.

| Action | What happens |
|--------|--------------|
| Tap | Select the next message |
| Hold (~1 s) | Send the selected message to every board in range |

The **EN/RST** button can't do this. It holds the chip in reset, so no code runs
while it's pressed and the firmware can't time the press. It just restarts the board.

### Messages

![The seven emoji](docs/emoji.png)

Thumbs up, smiley, rocket, party parrot, celebrate, a drone labelled "Let's go!", and a
QR code for [darrenhodder.ca](https://www.darrenhodder.ca/) labelled "Scan me!". They
cycle in that order.

On a screen the emoji are animated: the thumb pumps, the smiley winks, the rocket flies
through passing stars, the parrot bobs to the music, the popper bursts, and the drone
hovers. The QR code stays still so a phone can scan it; hold the phone close, as it's
only about 9 mm across on the 0.96" screen.

### What each board shows

| | With a screen (Heltecs) | Without a screen (DevKit) |
|---|---|---|
| Message selected | Emoji, name and `n/7` | LEDs pulse *n* times (1 = thumbs up … 7 = QR code) |
| Message sent | Emoji and `SENT!` for 1.5 s (`FAILED` if no broadcast went out) | One solid flash (none if the send failed) |
| Message received | Emoji, animated, with the sender's MAC ending, for 5 s, then the splash, **and** the LED flashes very fast | LEDs flash very fast for 5 s |
| At startup, after a received message, and after 10 s with nothing happening | "Elf Pager" splash with the Robotics Centre logo | — |
| 30 s on the splash | Screen switches off, to save battery | — |

The LEDs flash on every received message, screen or not, to catch the eye.

A received message switches the screen back on and shows itself, then goes back to the
splash rather than the menu. A button press wakes
the screen (from off or from the splash) to the selected message, and that press does
nothing else, so a sleeping board never sends a message you can't see.

The radio keeps listening while the screen is off, and that's most of the power draw:
an ESP32-S3 receiving on Wi-Fi takes roughly 100 mA, the OLED tens of mA at most.

If a Heltec's screen doesn't respond at startup, it falls back to the LED.

Every received message also goes to the buzzer, which is a stub for now (see below).

## Boards

| Board | Chip | Feature | Screen | LEDs |
|-------|------|---------|--------|------|
| ESP32 DevKit | ESP32 | `devkit` (default) | none | GPIO2 (blue, onboard), GPIO4 (external, ~220 Ω to GND) |
| Heltec WiFi LoRa 32 V3 | ESP32-S3 | `heltec-v3` | 0.96" SSD1306 128×64, I²C on GPIO17/18, reset GPIO21, power via Vext GPIO36 | GPIO35 (white) |
| Heltec WiFi LoRa 32 V4 (HTIT-WB32LAF, ESP32-S3R2) | ESP32-S3 | `heltec-v4` | Same as the V3 | GPIO35 (white) |

ESP-NOW works the same on both chips, so the DevKit and the Heltecs all talk to
each other. The Heltecs also send and listen on LoRa, which only they have (see
[LoRa](#lora) below).

The V4 also comes in an ESP32-S3R8 version, whose 8 MB PSRAM takes GPIO33–37 and
moves Vext. That version isn't supported yet: its screen would stay blank.

To add a board, add a feature for it in `Cargo.toml` and a pin block in `src/main.rs`.

## Build & flash

```sh
. ~/export-esp.sh
cargo devkit      # build, flash and monitor a DevKit
cargo heltec      # build, flash and monitor a Heltec V3
cargo heltec4     # build, flash and monitor a Heltec V4
```

`cargo build-devkit`, `cargo build-heltec` and `cargo build-heltec4` build without flashing.
The V3 shows up as `/dev/cu.usbserial-*` (CP2102 chip); the V4 uses the ESP32-S3's
native USB and shows up as `/dev/cu.usbmodem*`. On the V4, the monitor restarts the
board when it connects, so the first few boot lines are lost.
With more than one board plugged in, choose the port:

```sh
ESPFLASH_PORT=/dev/cu.usbserial-0001 cargo heltec
```

## Radio

Boards talk over [ESP-NOW](https://docs.espressif.com/projects/esp-idf/en/latest/esp32/api-reference/network/esp_now.html),
Espressif's connectionless protocol on top of Wi-Fi. There's no router, pairing
or setup: flash the firmware onto each board and they find each other.

- **Send:** the message is broadcast three times, 30 ms apart. Broadcasts get no
  acknowledgement, so the repeats cover dropped frames.
- **Packet:** `ESPPING2` (8 bytes), then a random nonce (`u32`, little-endian), then the
  message number (1 byte). The nonce lets a receiver ignore repeats of a send it has
  already shown; it remembers the last 8 sends, so repeats are caught even when several
  boards send at once. The magic bytes keep it from reacting to other ESP-NOW traffic, and
  their last character is the format version.
- **Range:** receivers don't forward messages, so only boards within direct radio
  range react. That's typically tens of metres indoors, and more with clear line of
  sight.
- **Channel:** everything runs on Wi-Fi channel 1, the default. All boards
  must be on the same channel.

The serial monitor logs each send and receive, including the sender's MAC address,
which radio it came over, and signal strength (RSSI).

### LoRa

The Heltecs send every message over LoRa as well as ESP-NOW, and listen on both. LoRa
reaches much further, hundreds of metres indoors and kilometres in the open, but only
between Heltecs: the DevKit has no LoRa radio, and messages aren't relayed to it.

- **Settings:** 915 MHz (the 902–928 MHz band used in Canada and the US), spreading
  factor 9, 125 kHz, coding rate 4/5, and the "private" sync word (0x12), so LoRaWAN and
  Meshtastic traffic is filtered out. One packet takes about 185 ms on air. Boards sold
  for 868 MHz need `FREQUENCY_HZ` and the image calibration changed in `src/lora.rs`.
- **Send:** each message goes out twice, 60–260 ms apart, in the background.
- **Packet:** `ELFLORA1`, the nonce and the message number as above, then the
  sender's MAC (6 bytes). LoRa frames carry no sender address, and the MAC lets a board
  recognise a send that also arrived over ESP-NOW and show it once.
- **Power:** the SX1262 transmits at 14 dBm on the V3. On the V4 it's set to 5 dBm and the
  front-end module amplifies that; check the output if you need a specific level.
- **V4 front end:** GPIO7 powers it and GPIO2 enables it. At power-up GPIO2 says which
  chip is fitted, and the firmware switches it between transmit and receive with GPIO5
  (V4.3, KCT8103L) or GPIO46 (V4.2, GC1109). The boot log says which it found.

Keep the LoRa antenna attached: transmitting without one can damage the radio. If the
LoRa radio doesn't answer at startup, the board carries on with ESP-NOW only, and says so
in the log.

Like ESP-NOW, LoRa packets aren't encrypted or signed: anyone with a LoRa receiver on
the same settings can read them, and send their own.

## Buzzer (stub)

`src/buzzer.rs` has a short placeholder tune for each message and a `Buzzer` that
the main loop already calls on every received message. For now `play` only logs the
tune. The file's header lists the steps to drive a real piezo: pick a pin, use the
LEDC peripheral for the pitch, and play without blocking.

## Emoji and logo art

The bitmaps in `src/emoji_art.rs` are generated from simple shapes by
`tools/gen_emoji.py`. To change one, edit its function in the script and run:

```sh
python3 tools/gen_emoji.py --preview docs/emoji.png
```

`--preview` also writes the preview image (first frames) and prints each emoji as ASCII.
`--frames sheet.png` writes every animation frame, one emoji per row. Each emoji
function returns its frames and the order to play them in, one step per 150 ms.

The QR code is encoded by the script itself (version 2, error correction L, no
packages needed). To point it somewhere else, change `QR_URL`; it must be 32 bytes or
fewer.

The splash logo in `src/splash_art.rs` is converted from `docs/robotics-centre-logo.png`
by `tools/gen_logo.py`. It keeps the orange pixels and scales them to fit under the
title. To use a new logo, replace the PNG and run:

```sh
python3 tools/gen_logo.py --preview    # also writes docs/splash_logo.png
```

## Hardware: ESP32 DevKit

**Chip:** Espressif **ESP32-D0WD-V3**, silicon revision **v3.1** (classic ESP32,
dual-core, no embedded flash). Module is most likely an **ESP32-WROOM-32E**,
which is the standard module for v3 silicon on DevKit boards.

Read from the board with `espflash board-info`:

```
Chip type:         esp32 (revision v3.1)
Crystal frequency: 40 MHz
Flash size:        4MB
Features:          WiFi, BT, Dual Core, 240MHz, VRef calibration in efuse, Coding Scheme None
Security features: None
```

### Processing & memory

| Feature | Detail |
|---------|--------|
| CPU | 2× Xtensa LX6 cores, up to 240 MHz (Rust target `xtensa-esp32-none-elf`) |
| ULP coprocessor | Ultra-low-power core that keeps running in deep sleep |
| SRAM | 520 KB internal |
| ROM | 448 KB (bootloader and core functions) |
| RTC memory | 16 KB (8 KB fast + 8 KB slow), retained in deep sleep |
| Flash | 4 MB external SPI flash |
| PSRAM | None on this module; the chip supports up to 8 MB external PSRAM (WROVER modules) |
| Crystal | 40 MHz |

### Wireless

| Feature | Detail |
|---------|--------|
| Wi-Fi | 802.11 b/g/n, 2.4 GHz, up to 150 Mbps; station, soft-AP and both at once |
| Bluetooth | v4.2 Classic (BR/EDR) and Bluetooth Low Energy |
| Antenna | PCB trace antenna on the module |

### Peripherals

| Peripheral | Count / detail |
|------------|----------------|
| GPIO | 34 on the chip (fewer broken out on the DevKit) |
| ADC | 12-bit SAR, 18 channels (ADC1: 8 ch on GPIO32–39; ADC2: 10 ch, unusable while Wi-Fi is on) |
| DAC | 2× 8-bit (GPIO25, GPIO26) |
| Touch sensors | 10 capacitive touch inputs |
| Hall sensor | Built-in (dropped from ESP-IDF v5 drivers) |
| UART | 3 |
| SPI | 4 (2 used for flash; HSPI and VSPI are free) |
| I²C | 2 |
| I²S | 2 (audio, also drives parallel LCD/camera) |
| SD/SDIO/MMC | 1 host controller, plus an SDIO/SPI slave |
| Ethernet | 10/100 MAC (needs an external RMII PHY) |
| TWAI | 1 (CAN 2.0 compatible) |
| RMT | 8 channels (IR remote, WS2812 LED strips, etc.) |
| LED PWM (LEDC) | 16 channels |
| Motor PWM (MCPWM) | 2 units |
| Pulse counter (PCNT) | 8 units |
| Timers | 4× 64-bit general-purpose timers, 3 watchdogs, RTC timer |

### Security & crypto

- Secure Boot (v2 with RSA-PSS, available from rev v3) and flash encryption
- 1024-bit eFuse OTP storage
- Hardware acceleration for AES, SHA-2 and RSA, plus a true random number generator

None of the security features are enabled on this board.

### Power

- Runs on 3.3 V (3.0–3.6 V)
- Modes: active, modem-sleep, light-sleep, deep-sleep (~10 µA for the chip) and hibernation

### DevKit board

- CP210x USB-to-UART bridge (shows up as `/dev/cu.usbserial-0001`)
- 3.3 V regulator fed from USB 5 V
- **EN** button: resets the chip and starts this program again
- **BOOT** button: GPIO0. Picks and sends messages; held during reset, it enters the serial bootloader
- Red power LED, plus the blue LED on GPIO2

### Pin notes

- **GPIO6–11** connect to the flash chip. Don't use them.
- **GPIO34–39** are input-only and have no internal pull-up or pull-down.
- **Strapping pins** (GPIO0, 2, 5, 12, 15) set the boot mode at reset. Don't hold
  them at the wrong level during power-up. GPIO2 must be low or floating to enter
  download mode, which is fine for the LED here.

## Hardware: Heltec WiFi LoRa 32 V3

Read from the board with `espflash board-info`: **ESP32-S3** (revision v0.2), 8 MB
embedded flash (an ESP32-S3FN8), Wi-Fi and BLE.

- 2× Xtensa LX7 cores at 240 MHz, 512 KB SRAM, no PSRAM
- Wi-Fi 802.11 b/g/n and Bluetooth 5 LE (no Classic Bluetooth)
- Semtech SX1262 LoRa radio (sold in 433 MHz and 868/915 MHz versions), on its own antenna connector
- 0.96" SSD1306 OLED, 128×64, I²C
- CP2102 USB-to-UART bridge, **PRG** (GPIO0) and **RST** buttons, white LED on GPIO35
- LiPo battery connector with charging
- Vext (GPIO36) switches 3.3 V to the OLED and external parts: drive it low to power them

Never transmit on LoRa without an antenna attached: it can damage the radio.

## Hardware: Heltec WiFi LoRa 32 V4

Model HTIT-WB32LAF, board revision V4.3. Read from the board with `espflash board-info`:
**ESP32-S3** (revision v0.2), 16 MB flash. This one is the **ESP32-S3R2** version (2 MB
PSRAM), confirmed by the screen working on the V3 pins.

Differences from the V3:

- Native USB-C straight into the ESP32-S3 (GPIO19/20), no USB-serial chip
- 16 MB flash instead of 8 MB, plus 2 MB PSRAM (not used by this firmware)
- LoRa transmit power up to 28 dBm through a front-end module
- Solar input and a GNSS connector

The screen, LED, PRG button and Vext pins are the same as the V3.

