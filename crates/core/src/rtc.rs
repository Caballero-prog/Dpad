//! The cartridge real-time clock: a Seiko S-3511 on the cartridge's GPIO
//! port (GBATEK, "GBA Cart Real-Time Clock"). Pokémon Ruby, Sapphire and
//! Emerald and a few other games have one.
//!
//! **GPIO port.** Three halfword registers in the ROM area:
//!
//! | Address | Register |
//! |---|---|
//! | `0x0800_00C4` | Data: pins 0–3 |
//! | `0x0800_00C6` | Direction: a set bit makes that pin an output of the GBA |
//! | `0x0800_00C8` | Control: bit 0 set makes the registers readable; otherwise reads give the ROM |
//!
//! **Pins.** 0 = SCK (clock), 1 = SIO (data), 2 = CS (chip select). A
//! transfer starts with CS low then high; each bit is sent by taking SCK low
//! with the bit on SIO, then high. A read bit appears on SIO when SCK goes
//! high. Bytes go least significant bit first.
//!
//! **Commands.** The first byte (as it arrives, bit 0 first) has `6` in its
//! low nibble, the command in bits 4–6 and "read" in bit 7:
//!
//! | Command | Bytes after it |
//! |---|---|
//! | 0 reset | none (control becomes 0) |
//! | 2 date and time | 7: year, month, day, weekday, hour, minute, second |
//! | 4 control (status) | 1: bit 6 = 24-hour clock |
//! | 6 time | 3: hour, minute, second |
//!
//! The date and time are BCD. The year counts from 2000; weekday 0 is
//! Sunday. In 12-hour mode the hour is 0–11.
//!
//! **Time.** The host sets it ([`Rtc::set_time`]); the clock reads it when
//! a date or time command starts. A game setting the clock is ignored, as in
//! mGBA, so the game always shows the PC's time. This follows mGBA's
//! `gpio.c`, transfer steps included.

use serde::{Deserialize, Serialize};

/// A moment, as the host's clock gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ClockTime {
    /// e.g. 2026.
    pub year: u16,
    /// 1–12.
    pub month: u8,
    /// 1–31.
    pub day: u8,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: u8,
    /// 0–23.
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// The data bytes each command moves.
const COMMAND_BYTES: [u8; 8] = [0, 0, 7, 0, 1, 0, 3, 0];
const RESET: u8 = 0;
const DATE_TIME: u8 = 2;
const CONTROL: u8 = 4;
const TIME: u8 = 6;

/// Control bit: the hour counts to 23, not 11.
const HOUR_24: u8 = 0x40;

#[derive(Serialize, Deserialize)]
pub struct Rtc {
    // GPIO port.
    pins: u16,
    direction: u16,
    readable: bool,

    // The chip.
    /// 0: waiting for CS low and SCK high; 1: for CS high; 2: moving bits.
    step: u8,
    bits: u8,
    bits_read: u8,
    /// The command byte, or 0 between commands.
    command: u8,
    command_active: bool,
    bytes_left: i32,
    control: u8,
    /// The BCD bytes a date-time read gives (time reads give the last 3).
    time: [u8; 7],
    now: ClockTime,
}

impl Rtc {
    pub fn new() -> Self {
        Self {
            pins: 0,
            direction: 0,
            readable: false,
            step: 0,
            bits: 0,
            bits_read: 0,
            command: 0,
            command_active: false,
            bytes_left: 0,
            control: HOUR_24,
            time: [0; 7],
            now: ClockTime {
                year: 2000,
                month: 1,
                day: 1,
                weekday: 6,
                ..ClockTime::default()
            },
        }
    }

    pub fn set_time(&mut self, now: ClockTime) {
        self.now = now;
    }

    /// Whether reads of the port give its registers (else the ROM).
    pub fn readable(&self) -> bool {
        self.readable
    }

    /// Reads a port register; `offset` is `0xC4`, `0xC6` or `0xC8`.
    pub fn read(&self, offset: u32) -> u16 {
        match offset {
            0xC4 => self.pins,
            0xC6 => self.direction,
            _ => u16::from(self.readable),
        }
    }

    /// Writes a port register; `offset` is `0xC4`, `0xC6` or `0xC8`.
    pub fn write(&mut self, offset: u32, value: u16) {
        match offset {
            0xC4 => {
                // Only the GBA's outputs change; the chip drives the rest.
                self.pins = (self.pins & !self.direction) | (value & self.direction);
                self.pins_changed();
            }
            0xC6 => self.direction = value & 0xF,
            _ => self.readable = value & 1 != 0,
        }
    }

    /// The chip drives its pins: those the GBA isn't driving.
    fn output(&mut self, pins: u16) {
        if self.readable {
            self.pins = (self.pins & self.direction) | (pins & !self.direction & 0xF);
        }
    }

    fn pins_changed(&mut self) {
        let pins = self.pins;
        match self.step {
            0 => {
                if pins & 5 == 1 {
                    self.step = 1;
                }
            }
            1 => {
                if pins & 5 == 5 {
                    self.step = 2;
                } else if pins & 5 != 1 {
                    self.step = 0;
                }
            }
            _ => {
                if pins & 1 == 0 {
                    // SCK low: the GBA puts a bit on SIO.
                    let bit = u8::from(pins & 2 != 0);
                    self.bits = (self.bits & !(1 << self.bits_read)) | bit << self.bits_read;
                } else if pins & 4 != 0 {
                    // SCK high with CS high: the bit moves.
                    if self.command & 0x80 == 0 {
                        self.bits_read += 1;
                        if self.bits_read == 8 {
                            self.take_byte();
                        }
                    } else {
                        let bit = self.next_bit();
                        self.output(5 | bit << 1);
                        self.bits_read += 1;
                        if self.bits_read == 8 {
                            self.bits_read = 0;
                            self.bytes_left -= 1;
                            if self.bytes_left <= 0 {
                                self.end_command();
                            }
                        }
                    }
                } else {
                    // CS low: the transfer ends.
                    self.bits_read = 0;
                    self.bytes_left = 0;
                    self.end_command();
                    self.step = (pins & 1) as u8;
                    self.output(1);
                }
            }
        }
    }

    fn end_command(&mut self) {
        self.command_active = false;
        self.command = 0;
    }

    fn take_byte(&mut self) {
        self.bytes_left -= 1;
        if !self.command_active {
            let byte = self.bits;
            if byte & 0xF == 6 {
                let command = (byte >> 4) & 7;
                self.command = byte;
                self.bytes_left = i32::from(COMMAND_BYTES[usize::from(command)]);
                self.command_active = self.bytes_left > 0;
                match command {
                    RESET => self.control = 0,
                    DATE_TIME | TIME => self.latch_time(),
                    _ => {}
                }
            } else {
                warn_once!("the clock got a command byte it doesn't know ({byte:#04X})");
            }
        } else if (self.command >> 4) & 7 == CONTROL {
            self.control = self.bits;
        }
        // Writes to the date and time are ignored (see the top).
        self.bits = 0;
        self.bits_read = 0;
        if self.bytes_left <= 0 {
            self.end_command();
        }
    }

    /// The next bit a read command sends.
    fn next_bit(&self) -> u16 {
        if !self.command_active {
            return 0;
        }
        let byte = match (self.command >> 4) & 7 {
            CONTROL => self.control,
            DATE_TIME | TIME => {
                let index = 7 - self.bytes_left;
                self.time[index.clamp(0, 6) as usize]
            }
            _ => 0,
        };
        u16::from((byte >> self.bits_read) & 1)
    }

    fn latch_time(&mut self) {
        let t = self.now;
        let hour = if self.control & HOUR_24 != 0 {
            t.hour
        } else {
            t.hour % 12
        };
        self.time = [
            bcd(t.year.saturating_sub(2000) % 100),
            bcd(t.month.into()),
            bcd(t.day.into()),
            bcd(t.weekday.into()),
            bcd(hour.into()),
            bcd(t.minute.into()),
            bcd(t.second.into()),
        ];
    }
}

fn bcd(value: u16) -> u8 {
    let value = value % 100;
    (((value / 10) << 4) | (value % 10)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCK: u16 = 1;
    const SIO: u16 = 2;
    const CS: u16 = 4;

    /// A game talking to the clock the way Pokémon's library does.
    struct Game(Rtc);

    impl Game {
        fn new() -> Self {
            let mut rtc = Rtc::new();
            rtc.write(0xC8, 1);
            rtc.set_time(ClockTime {
                year: 2026,
                month: 12,
                day: 8,
                weekday: 2,
                hour: 21,
                minute: 45,
                second: 9,
            });
            Self(rtc)
        }

        fn pins(&mut self, value: u16) {
            self.0.write(0xC4, value);
        }

        fn start(&mut self) {
            self.0.write(0xC6, 7);
            self.pins(SCK);
            self.pins(SCK | CS);
        }

        fn stop(&mut self) {
            self.0.write(0xC6, 7);
            self.pins(SCK);
        }

        /// Sends a byte: a command goes most significant bit first, data
        /// least significant first (Pokémon's `siirtc.c`).
        fn send_bits(&mut self, byte: u8, order: impl Iterator<Item = u8>) {
            self.0.write(0xC6, 7);
            for i in order {
                let bit = u16::from((byte >> i) & 1) << 1;
                self.pins(CS | bit);
                self.pins(CS | bit | SCK);
            }
        }

        fn send(&mut self, byte: u8) {
            self.send_bits(byte, 0..8);
        }

        /// The game's command byte: `0110`, the command (its own
        /// numbering: 0 reset, 1 status, 2 date-time, 3 time), read.
        fn send_command(&mut self, command: u8, read: bool) {
            self.send_bits(0x60 | command << 1 | u8::from(read), (0..8).rev());
        }

        /// Reads a byte, least significant bit first.
        fn receive(&mut self) -> u8 {
            self.0.write(0xC6, 5); // SIO is the chip's
            let mut byte = 0;
            for i in 0..8 {
                self.pins(CS);
                self.pins(CS | SCK);
                byte |= (((self.0.read(0xC4) & SIO) >> 1) as u8) << i;
            }
            byte
        }

        fn command(&mut self, command: u8, read: bool, count: usize) -> Vec<u8> {
            self.start();
            self.send_command(command, read);
            let out = (0..count).map(|_| self.receive()).collect();
            self.stop();
            out
        }
    }

    // The game's command numbers.
    const G_RESET: u8 = 0;
    const G_STATUS: u8 = 1;
    const G_DATE_TIME: u8 = 2;
    const G_TIME: u8 = 3;

    #[test]
    fn date_and_time_read_as_bcd() {
        let mut game = Game::new();
        let out = game.command(G_DATE_TIME, true, 7);
        assert_eq!(out, [0x26, 0x12, 0x08, 0x02, 0x21, 0x45, 0x09]);
        assert_eq!(game.command(G_TIME, true, 3), [0x21, 0x45, 0x09]);
    }

    #[test]
    fn control_round_trip_and_12_hour_mode() {
        let mut game = Game::new();
        assert_eq!(game.command(G_STATUS, true, 1), [HOUR_24]);
        game.start();
        game.send_command(G_STATUS, false);
        game.send(0x00);
        game.stop();
        assert_eq!(game.command(G_STATUS, true, 1), [0]);
        assert_eq!(game.command(G_TIME, true, 3), [0x09, 0x45, 0x09]);
        game.command(G_RESET, false, 0);
        assert_eq!(game.command(G_STATUS, true, 1), [0]);
    }

    #[test]
    fn setting_the_clock_is_ignored() {
        let mut game = Game::new();
        game.start();
        game.send_command(G_DATE_TIME, false);
        for byte in [0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00] {
            game.send(byte);
        }
        game.stop();
        assert_eq!(game.command(G_TIME, true, 3), [0x21, 0x45, 0x09]);
    }

    #[test]
    fn registers_read_only_when_readable() {
        let mut rtc = Rtc::new();
        rtc.write(0xC6, 7);
        assert!(!rtc.readable());
        rtc.write(0xC8, 1);
        assert!(rtc.readable());
        assert_eq!(rtc.read(0xC6), 7);
        assert_eq!(rtc.read(0xC8), 1);
    }
}
