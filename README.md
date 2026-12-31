<div align="center">

[<img src="docs/cover.jpg" width="100%" alt="MV-DECK ZERO, a handheld Linux lab for connected devices: a dark handheld with a 7 inch screen, joystick, dial, antennas and coloured lights. Render of the design model.">](https://clementinny.github.io/MV-DECK-ZERO/)

[**Turn it around in 3D**](https://clementinny.github.io/MV-DECK-ZERO/)　·　[**Watch it, 33 s**](https://clementinny.github.io/MV-DECK-ZERO/film.mp4)　·　[**Applications**](desktop/)　·　[**Boards**](docs/hardware/README.md)　·　[**Firmware**](docs/firmware.md)　·　[**Get in touch**](https://github.com/clementinny/MV-DECK-ZERO/issues/new?template=contact.yml)

</div>

# A lab for connected devices that fits in two hands

A wireless sensor misses four updates, then works again. By the time a laptop is open, the fault is gone.

**MV-DECK ZERO** is a handheld that is meant to be there when it happens. It puts a power monitor, a multimeter, a programmable supply, a signal generator, a radio receiver and the bus analysers on one screen and on **one time axis**, so that a dip in the supply and the packet that got lost can be seen side by side.

I am designing all of it: the electronics, the firmware of three microcontrollers, the Linux software and the case.

| | |
| --- | --- |
| **Software** | about 92,000 lines of Rust with its tests, 39 applications in one interface, in English and Romanian |
| **Firmware** | ESP32, RP2040 and ESP32-S3, in Rust without an operating system, over a binary protocol of my own |
| **Hardware** | 4 four-layer boards in KiCad with 485 footprints, and a fifth one, optional, for RF |
| **Size** | 178 commits; 591,508 lines added and 117,428 removed in the complete project, generated board files included |
| **Quality** | more than 700 automated tests; every change is built for Linux on x86-64 and ARM64, for Windows and for [all three microcontrollers](https://github.com/clementinny/MV-DECK-ZERO/actions/workflows/design.yml) |
| **Stage** | designed and checked only by its designer; the first board is about to be ordered. **None has been made yet**, so nothing here is a measured result |

## One screen for the whole bench

![Nine of the 39 applications: launcher, spectrum, DC supply, radio, timeline, RF bench, multimeter, GPS and lights. All data simulated.](docs/apps.jpg)

Every application runs today against a simulated deck that speaks the same protocol as the firmware. What is simulated says so on the screen.

| Field | What the applications do |
| --- | --- |
| **Power** | Supply monitor, programmable DC supply, I–V curves of parts, battery and charging |
| **Measuring** | Isolated multimeter with calibration history, thermometer, distance, motion, climate |
| **Signals** | Waveform generator, RF generator from 35 MHz to 4.4 GHz, component tester, spectrum and waterfall over RTL-SDR, FM radio |
| **Links** | LoRa, sub-GHz and 2.4 GHz packets, CAN, RS485, RS232, serial terminal with NMEA and Modbus, Wi-Fi and Bluetooth, NFC and 125 kHz tags, infrared remotes, GPS |
| **Unknown circuits** | Eight-line logic capture that finds UART, I²C and SPI by itself, SPI flash chips read twice, compared and searched, and Cortex-M processors halted, stepped and read over SWD |
| **Hidden devices** | In a rented room: lenses that shine back at a blinking lamp, transmitters that are new compared with outside, and Bluetooth trackers |
| **In the hand** | It notices when it is picked up, laid on its face, shaken or dropped, and answers with light, vibration and the screen; a guard sounds when somebody else moves it |
| **Evidence** | One timeline for all of it, automatic saving of the seconds around a fault, replay, comparison, repair jobs with notes, CSV export |

## The hardware

[![The deck turning and being taken apart. Animation of the design model.](docs/turn.webp)](https://clementinny.github.io/MV-DECK-ZERO/)

[![The case from behind and with its front removed. Render of the design model.](docs/case.jpg)](https://clementinny.github.io/MV-DECK-ZERO/)

<div align="center"><a href="https://clementinny.github.io/MV-DECK-ZERO/"><b>Open the model: turn it, look inside, take it apart</b></a></div>

![Renders of the four boards: MVZ-MAIN, MVZ-PWR, MVZ-PSU and MVZ-DMM](docs/boards.jpg)

| Board | What it does |
| --- | --- |
| **MVZ-MAIN** | ESP32 and RP2040, eight-way I²C multiplexer, CAN, RS485 and RS232 with protection, switched supplies for every group of modules |
| **MVZ-PWR** | Two-cell battery with USB-C charging from up to 15 V, battery meter, power latch, 5 V and 3.3 V rails |
| **MVZ-PSU** | 1 to 12 V at up to 1 A from a buck-boost converter, with an independent circuit that cuts the output off |
| **MVZ-DMM** | Multimeter behind a galvanic barrier: voltage, current, resistance, diodes, capacitance |

The boards in the model come from the KiCad files, with every tall part and room for each plug. A program checks them against the sockets in the walls: it found ten collisions, and that the main board could not have been put in. Both were solved before anything was printed.

The KiCad files are not in this repository. [Ask me about them](https://github.com/clementinny/MV-DECK-ZERO/issues/new?template=contact.yml).

```mermaid
flowchart LR
  subgraph Linux["NanoPi R76S · Linux"]
    app["Desktop application<br/>39 views, egui"] --- lib["Library<br/>decoding, logs, replay, analysis"]
  end
  lib <-->|"framed binary protocol, UART"| esp["ESP32<br/>sensors, radios, supply, meter"]
  lib <-->|"USB: keys, mouse, audio, 5 serial ports"| rp["RP2040<br/>panel, lights, sound, infrared"]
  lib <-->|USB| sdr["RTL-SDR"]
  lib <-->|"USB video"| cam["ESP32-S3<br/>camera"]
  esp --- psu["DC supply"] & dmm["Isolated multimeter"] & rf["LoRa · CC1101 · nRF24 · RF generator"] & sens["Sensors · NFC · CAN · clock"]
```

## Engineering that I would like you to look at

- **Outputs that fail safe.** Voltage and radio outputs need two deliberate presses, go off when the link is silent for a second, and are locked in the default firmware. The DC supply has a second meter and a cut-off that does not depend on the program. [Rules](docs/protocol.md) · [Drivers and their tests](firmware/drivers/)
- **One protocol, one implementation.** The ESP32, the RP2040 and Linux link the same `no_std` crate, so both ends of the wire cannot disagree. It frames with COBS, checks with CRC, counts losses and survives restarts. [Specification](docs/protocol.md) · [Code](protocol/)
- **Firmware updates that can go back.** A new program has to prove itself or the old one returns. CI plays this through in an emulator, with a damaged file as well. [How](docs/firmware.md#two-places-for-the-program)
- **A million rows in constant memory.** The replay tool peaks at 1,192 KiB for 1,000,000 rows and at 1,184 KiB for 1,000. [Reproduce it](rust/#memory-experiment)
- **Hardware checked by programs.** Part values, power budget, cable lists, shopping list and the room in the case are computed and compared in CI. The case check refuses a part that has no place.
- **Honest data.** A missing sample is never drawn as zero, simulated values are always marked, and every correction keeps the raw value. [What is proven and what is not](docs/software-status.md)

## Try it

The application needs no hardware. With [Rust](https://rustup.rs) installed:

```sh
git clone https://github.com/clementinny/MV-DECK-ZERO
cd MV-DECK-ZERO/desktop
cargo run --release --locked -- --simulate
```

On Linux install the [packages listed here](desktop/#run-it) first. Press **H** for the keys, and the **i** at the top for what every control does.

The first question of the project, four missing messages and the voltage dip before them, also runs as a small [command-line tool](rust/) without any dependency:

![Replay of a simulated capture: the voltage falls to 2.810 V and four reports are missing between 1.4 and 1.7 seconds](rust/replay.svg)

## Where it stands

Of 111 planned features, 100 are written, 4 run on the simulator only, 2 are planned and 5 are optional. **Written does not mean measured:** the [bench checklist](docs/firmware.md#bench-checklist) has 47 checks that wait for the boards.

1. The first board, MVZ-PWR: made, soldered and measured step by step
2. The other boards, one at a time
3. Bench checks, then the case around measured parts
4. A real sensor fault, caught in the field

[Feature list](docs/inventory.md) · [Architecture and decisions](docs/architecture.md) · [Security](docs/security.md)

## Get in touch

Are you building something similar, or do you want one of these functions in your own project? **[Write to me](https://github.com/clementinny/MV-DECK-ZERO/issues/new?template=contact.yml).** I like talking to people who work in this field, sharing ideas and helping where I can, and I answer quickly.

About 96% of the code is here, with its real history. The board files, the parts and cable lists and the programs that draw the boards are kept apart: they have not been reviewed or built yet, so I would rather go through them with you than have someone order them unseen. Tell me what you are working on and we take it from there.

## How I work on it

MV-DECK ZERO is an original design: the idea, the architecture, the boards, the protocol, the interface and the case were made for this project. The libraries and the few pieces that come from others are [named here](LICENSE.md#from-others).

I set the goals and requirements, choose and source the parts and take the design decisions. Much of the code and the KiCad generators is written with AI coding agents (Claude Code, with Codex as reviewer), under rules that I keep strict: small pull requests, tests for everything, no invented measurements, one board ordered at a time, and measured before the next. The commits show who wrote what.

---

**Vasile Miron** · independent engineering project · since December 2026 · [© All rights reserved](LICENSE.md)
