//! The cartridge: the ROM image and its header.
//!
//! Header layout (GBATEK, "GBA Cartridge Header"), all at fixed offsets:
//! - `0xA0..0xAC` title, 12 ASCII bytes, padded with zeros
//! - `0xAC..0xB0` game code, 4 bytes (e.g. `BPGE` = LeafGreen, Europe/US)
//! - `0xB0..0xB2` maker code, 2 bytes (`01` = Nintendo)
//! - `0xB2` fixed value `0x96`: every real GBA ROM has it
//! - `0xBC` version
//! - `0xBD` header checksum over `0xA0..=0xBC`
//!
//! The save chip is found from the ROM's contents ([`crate::save`]); the bus
//! holds the chip itself.

use crate::rtc::Rtc;
use crate::save::SaveType;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The largest GBA ROM: the cartridge address space is 32 MB.
pub const MAX_ROM_SIZE: usize = 32 * 1024 * 1024;

/// The header ends at 0xC0; anything shorter can't be a GBA ROM.
const HEADER_END: usize = 0xC0;
const FIXED_VALUE_OFFSET: usize = 0xB2;
const FIXED_VALUE: u8 = 0x96;

/// Why a file can't be loaded. The messages are the Library's "can't open"
/// reasons (FerroBoy's docs/PLAN.md, section 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// Shorter than a GBA header.
    TooSmall { len: usize },
    /// Bigger than the 32 MB cartridge space.
    TooLarge { len: usize },
    /// Missing the fixed header byte every GBA ROM has.
    NotGba,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooSmall { len } => {
                write!(
                    f,
                    "The file is damaged or incomplete ({len} bytes, too small for a GBA game)"
                )
            }
            Self::TooLarge { len } => {
                write!(
                    f,
                    "Not a GBA game ({len} bytes, bigger than the 32 MB a cartridge can hold)"
                )
            }
            Self::NotGba => write!(f, "Not a GBA game"),
        }
    }
}

impl std::error::Error for LoadError {}

/// What the cartridge header says about the game.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Header {
    /// Up to 12 characters, e.g. `POKEMON LEAF`.
    pub title: String,
    /// 4 characters, e.g. `BPGE`. Saves are named after it (v1-notes).
    pub game_code: String,
    /// 2 characters, e.g. `01`.
    pub maker_code: String,
    pub version: u8,
    /// Whether the header checksum matches. The real BIOS refuses a bad one;
    /// we only log it, since some homebrew gets it wrong.
    pub checksum_ok: bool,
}

impl Header {
    /// Reads and checks the header of a ROM image.
    pub fn parse(rom: &[u8]) -> Result<Self, LoadError> {
        if rom.len() < HEADER_END {
            return Err(LoadError::TooSmall { len: rom.len() });
        }
        if rom.len() > MAX_ROM_SIZE {
            return Err(LoadError::TooLarge { len: rom.len() });
        }
        if rom[FIXED_VALUE_OFFSET] != FIXED_VALUE {
            return Err(LoadError::NotGba);
        }
        let header = Self {
            title: ascii_field(&rom[0xA0..0xAC]),
            game_code: ascii_field(&rom[0xAC..0xB0]),
            maker_code: ascii_field(&rom[0xB0..0xB2]),
            version: rom[0xBC],
            checksum_ok: checksum(rom) == rom[0xBD],
        };
        if !header.checksum_ok {
            tracing::warn!(game_code = %header.game_code, "cartridge header checksum doesn't match");
        }
        Ok(header)
    }
}

/// The header checksum: 0 minus every byte of `0xA0..=0xBC`, minus 0x19.
fn checksum(rom: &[u8]) -> u8 {
    rom[0xA0..=0xBC]
        .iter()
        .fold(0u8, |sum, &b| sum.wrapping_sub(b))
        .wrapping_sub(0x19)
}

/// A text field: up to the first zero byte, anything that isn't printable
/// ASCII shown as `?`, trailing spaces dropped.
fn ascii_field(bytes: &[u8]) -> String {
    let text: String = bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                char::from(b)
            } else {
                '?'
            }
        })
        .collect();
    text.trim_end().to_owned()
}

/// A cartridge plugged into the bus: the ROM and its parsed header.
#[derive(Serialize, Deserialize)]
pub struct Cartridge {
    #[serde(skip)]
    rom: Box<[u8]>,
    /// A hash of the whole ROM, to know a state's game by.
    pub(crate) id: u64,
    #[serde(skip)]
    header: Header,
    save_type: SaveType,
    /// The real-time clock on the GPIO port, if the game has one.
    pub(crate) rtc: Option<Rtc>,
}

/// Whether `name` appears anywhere in the ROM.
fn has_name(rom: &[u8], name: &[u8]) -> bool {
    rom.windows(name.len()).any(|w| w == name)
}

/// The GPIO port's registers: `0x0800_00C4`, `C6` and `C8`.
fn gpio_register(offset: usize) -> bool {
    matches!(offset, 0xC4 | 0xC6 | 0xC8)
}

impl Cartridge {
    pub fn new(rom: Vec<u8>) -> Result<Self, LoadError> {
        let header = Header::parse(&rom)?;
        let save_type = SaveType::detect(&rom);
        // Games built with Nintendo's clock library carry its name.
        let rtc = has_name(&rom, b"SIIRTC_V").then(Rtc::new);
        Ok(Self {
            id: crate::state::hash(&rom),
            rom: rom.into_boxed_slice(),
            header,
            save_type,
            rtc,
        })
    }

    /// Puts in the ROM of `other`, the same game (a state comes without).
    pub fn take_rom(&mut self, other: &mut Self) {
        self.rom = std::mem::take(&mut other.rom);
        self.header = std::mem::take(&mut other.header);
    }

    /// The ROM's length in bytes.
    pub fn rom_len(&self) -> usize {
        self.rom.len()
    }

    /// The GPIO port, when it shows instead of the ROM at `offset`.
    fn gpio(&self, offset: usize) -> Option<&Rtc> {
        self.rtc
            .as_ref()
            .filter(|rtc| rtc.readable() && gpio_register(offset & !1))
    }

    /// A halfword write to the ROM area: only the GPIO port takes it.
    pub fn write16(&mut self, addr: u32, value: u16) {
        let offset = (addr & 0x01FF_FFFE) as usize;
        if let Some(rtc) = self.rtc.as_mut().filter(|_| gpio_register(offset)) {
            rtc.write(offset as u32, value);
        }
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn save_type(&self) -> SaveType {
        self.save_type
    }

    /// Reads a byte from the ROM. `addr` is a bus address in any of the three
    /// ROM mirrors (`0x08..=0x0D`).
    pub fn read8(&self, addr: u32) -> u8 {
        let offset = (addr & 0x01FF_FFFF) as usize;
        if let Some(rtc) = self.gpio(offset) {
            return (rtc.read((offset & !1) as u32) >> ((offset & 1) * 8)) as u8;
        }
        match self.rom.get(offset) {
            Some(&b) => b,
            None => {
                let half = open_bus(offset);
                if offset & 1 == 0 {
                    half as u8
                } else {
                    (half >> 8) as u8
                }
            }
        }
    }

    /// Reads a halfword (the cartridge bus is 16 bits wide).
    pub fn read16(&self, addr: u32) -> u16 {
        let offset = (addr & 0x01FF_FFFE) as usize;
        if let Some(rtc) = self.gpio(offset) {
            return rtc.read(offset as u32);
        }
        match self.rom.get(offset..offset + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => open_bus(offset),
        }
    }
}

/// Reading past the end of the ROM: nothing drives the bus, so the address
/// lines the cartridge latched show through. Each halfword reads as its own
/// address divided by 2 (GBATEK, "GBA Cartridge Bus").
fn open_bus(offset: usize) -> u16 {
    (offset >> 1) as u16
}

/// A minimal valid ROM for tests: title `TEST GAME`, game code `ATSE`,
/// maker `01`, correct checksum.
#[cfg(test)]
pub(crate) fn test_rom(len: usize) -> Vec<u8> {
    let mut rom = vec![0u8; len.max(HEADER_END)];
    rom[0xA0..0xA9].copy_from_slice(b"TEST GAME");
    rom[0xAC..0xB0].copy_from_slice(b"ATSE");
    rom[0xB0..0xB2].copy_from_slice(b"01");
    rom[FIXED_VALUE_OFFSET] = FIXED_VALUE;
    rom[0xBD] = checksum(&rom);
    rom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_header_fields() {
        let mut rom = test_rom(0x200);
        rom[0xBC] = 2;
        rom[0xBD] = checksum(&rom);
        let h = Header::parse(&rom).unwrap();
        assert_eq!(h.title, "TEST GAME");
        assert_eq!(h.game_code, "ATSE");
        assert_eq!(h.maker_code, "01");
        assert_eq!(h.version, 2);
        assert!(h.checksum_ok);
    }

    #[test]
    fn a_full_length_title_has_no_terminator() {
        let mut rom = test_rom(0x200);
        rom[0xA0..0xAC].copy_from_slice(b"POKEMON LEAF");
        assert_eq!(Header::parse(&rom).unwrap().title, "POKEMON LEAF");
    }

    #[test]
    fn odd_bytes_in_text_show_as_question_marks() {
        let mut rom = test_rom(0x200);
        rom[0xA0..0xA4].copy_from_slice(&[b'A', 0xFF, b'B', b' ']);
        rom[0xA4] = 0;
        assert_eq!(Header::parse(&rom).unwrap().title, "A?B");
    }

    #[test]
    fn bad_checksum_still_loads() {
        let mut rom = test_rom(0x200);
        rom[0xBD] ^= 0xFF;
        assert!(!Header::parse(&rom).unwrap().checksum_ok);
    }

    #[test]
    fn rejects_files_that_are_not_gba_games() {
        assert_eq!(
            Header::parse(&[0; 0x10]),
            Err(LoadError::TooSmall { len: 0x10 })
        );
        let mut rom = test_rom(0x200);
        rom[FIXED_VALUE_OFFSET] = 0;
        assert_eq!(Header::parse(&rom), Err(LoadError::NotGba));
        let too_big = MAX_ROM_SIZE + 1;
        assert_eq!(
            Header::parse(&vec![0; too_big]),
            Err(LoadError::TooLarge { len: too_big })
        );
    }

    #[test]
    fn reads_rom_through_every_mirror() {
        let mut rom = test_rom(0x200);
        rom[0x100..0x102].copy_from_slice(&[0x34, 0x12]);
        let cart = Cartridge::new(rom).unwrap();
        // Three 32 MB windows (wait states 0, 1, 2).
        for base in [0x0800_0000, 0x0A00_0000, 0x0C00_0000] {
            assert_eq!(cart.read16(base + 0x100), 0x1234);
            assert_eq!(cart.read8(base + 0x101), 0x12);
        }
        // 0x0D is the second half of the 0x0C window, not another mirror:
        // offset 0x0100_0100 is past this small ROM's end.
        assert_eq!(cart.read16(0x0D00_0100), 0x0080);
    }

    #[test]
    fn past_the_end_reads_the_address() {
        let cart = Cartridge::new(test_rom(0x200)).unwrap();
        // Halfword at offset 0x1000 reads 0x1000 / 2 = 0x0800.
        assert_eq!(cart.read16(0x0800_1000), 0x0800);
        assert_eq!(cart.read8(0x0800_1000), 0x00);
        assert_eq!(cart.read8(0x0800_1001), 0x08);
        // High offsets wrap to 16 bits.
        assert_eq!(cart.read16(0x09FF_FFFE), 0xFFFF);
    }
}
