//! The cartridge's save chip, at `0x0E00_0000` (GBATEK, "GBA Cart Backup").
//!
//! **Which chip.** The cartridge doesn't say. Games built with Nintendo's SDK
//! carry the name of the SDK's save library in the ROM, so we search for it
//! (v1-notes): `FLASH1M_V` 128 KB Flash, `FLASH512_V` or `FLASH_V` 64 KB
//! Flash, `SRAM_V` or `SRAM_F_V` 32 KB SRAM (or FRAM, which works the same),
//! `EEPROM_V` EEPROM (512 bytes or 8 KB: [`crate::eeprom`], on the ROM bus at
//! `0x0D00_0000`, not here).
//!
//! **SRAM** is plain memory on an 8-bit bus, repeating every 32 KB.
//!
//! **Flash** is read like memory, but changing it takes commands. Each starts
//! with the unlock sequence: `0xAA` to `5555`, then `0x55` to `2AAA`, then the
//! command byte to `5555`:
//!
//! | Command | Meaning |
//! |---|---|
//! | `90` / `F0` | Enter / leave ID mode: reading 0 and 1 gives the maker and device IDs |
//! | `80`, unlock, `10` to `5555` | Erase the whole chip to `0xFF` |
//! | `80`, unlock, `30` to a sector | Erase that 4 KB sector to `0xFF` |
//! | `A0`, then a byte anywhere | Write that byte |
//! | `B0`, then a byte to `0000` | Choose the 64 KB bank (128 KB chips) |
//!
//! Real chips take milliseconds to erase and write, and games poll until the
//! data reads back right; here both finish at once, which those polls accept.
//! We report the chips mGBA reports: a Sanyo 128 KB and a Panasonic 64 KB.
//!
//! A blank save is all `0xFF`, as on an erased chip.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::eeprom::Eeprom;

/// What kind of save chip the game uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SaveType {
    None,
    Sram,
    Flash64,
    Flash128,
    /// 512 bytes or 8 KB; the bus finds out which as the game uses it.
    Eeprom,
}

impl SaveType {
    /// Finds the save library's name in the ROM.
    pub fn detect(rom: &[u8]) -> Self {
        // Longer names first: "FLASH_V" must not hide "FLASH1M_V".
        const NAMES: [(&[u8], SaveType); 6] = [
            (b"FLASH1M_V", SaveType::Flash128),
            (b"FLASH512_V", SaveType::Flash64),
            (b"FLASH_V", SaveType::Flash64),
            (b"SRAM_F_V", SaveType::Sram),
            (b"SRAM_V", SaveType::Sram),
            (b"EEPROM_V", SaveType::Eeprom),
        ];
        for (name, kind) in NAMES {
            if rom.windows(name.len()).any(|w| w == name) {
                return kind;
            }
        }
        SaveType::None
    }

    /// The save file's size in bytes (0 when nothing is saved; the most an
    /// EEPROM holds).
    pub fn size(self) -> usize {
        match self {
            SaveType::Sram => 32 * 1024,
            SaveType::Flash64 => 64 * 1024,
            SaveType::Flash128 => 128 * 1024,
            SaveType::Eeprom => 8 * 1024,
            SaveType::None => 0,
        }
    }
}

impl fmt::Display for SaveType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SaveType::None => "no save",
            SaveType::Sram => "SRAM 32 KB",
            SaveType::Flash64 => "Flash 64 KB",
            SaveType::Flash128 => "Flash 128 KB",
            SaveType::Eeprom => "EEPROM",
        })
    }
}

/// Why a save file wasn't loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// The game has no save chip we emulate.
    NoSave(SaveType),
    /// The file isn't the size of this game's save chip.
    WrongSize { expected: usize, found: usize },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSave(kind) => write!(f, "This game has no save to load ({kind})"),
            Self::WrongSize { expected, found } => {
                write!(
                    f,
                    "The save file is {found} bytes; this game's save is {expected} bytes"
                )
            }
        }
    }
}

impl std::error::Error for SaveError {}

/// Maker and device IDs reported in Flash ID mode.
const SANYO_128K: [u8; 2] = [0x62, 0x13];
const PANASONIC_64K: [u8; 2] = [0x32, 0x1B];
const BANK_SIZE: usize = 64 * 1024;
const SECTOR_SIZE: usize = 4 * 1024;

/// Where the Flash command sequence has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Flash {
    Ready,
    /// `0xAA` written to `5555`.
    Unlock1,
    /// Then `0x55` to `2AAA`: the next write to `5555` is a command.
    Unlock2,
    /// Command `A0`: the next write is data.
    Write,
    /// Command `B0`: the next write to `0000` picks the bank.
    Bank,
}

#[derive(Serialize, Deserialize)]
pub struct SaveChip {
    kind: SaveType,
    data: Box<[u8]>,
    flash: Flash,
    /// Command `80` seen: the next command may erase.
    erase_armed: bool,
    id_mode: bool,
    /// The 64 KB bank of a 128 KB Flash chip in view.
    bank: usize,
    /// The game changed the save since [`SaveChip::take_dirty`] last asked.
    dirty: bool,
    /// EEPROM games: the chip, which keeps its own data.
    eeprom: Option<Eeprom>,
}

impl SaveChip {
    pub fn new(kind: SaveType) -> Self {
        let eeprom = (kind == SaveType::Eeprom).then(Eeprom::new);
        let size = if eeprom.is_some() { 0 } else { kind.size() };
        Self {
            kind,
            data: vec![0xFF; size].into_boxed_slice(),
            flash: Flash::Ready,
            erase_armed: false,
            id_mode: false,
            bank: 0,
            dirty: false,
            eeprom,
        }
    }

    pub fn kind(&self) -> SaveType {
        self.kind
    }

    pub fn data(&self) -> &[u8] {
        match &self.eeprom {
            Some(chip) => chip.data(),
            None => &self.data,
        }
    }

    /// Replaces the save with a file's contents.
    pub fn load(&mut self, bytes: &[u8]) -> Result<(), SaveError> {
        if let Some(chip) = &mut self.eeprom {
            return chip.load(bytes).map_err(|expected| SaveError::WrongSize {
                expected,
                found: bytes.len(),
            });
        }
        if self.data.is_empty() {
            return Err(SaveError::NoSave(self.kind));
        }
        if bytes.len() != self.data.len() {
            return Err(SaveError::WrongSize {
                expected: self.data.len(),
                found: bytes.len(),
            });
        }
        self.data.copy_from_slice(bytes);
        self.dirty = false;
        Ok(())
    }

    /// Notes that the save isn't what it was.
    pub fn set_dirty(&mut self) {
        self.dirty = true;
    }

    /// Whether the game changed its save since the last call.
    pub fn take_dirty(&mut self) -> bool {
        let eeprom = self.eeprom.as_mut().is_some_and(Eeprom::take_dirty);
        std::mem::take(&mut self.dirty) | eeprom
    }

    /// The EEPROM chip, for EEPROM games.
    pub fn eeprom(&self) -> Option<&Eeprom> {
        self.eeprom.as_ref()
    }

    pub fn eeprom_mut(&mut self) -> Option<&mut Eeprom> {
        self.eeprom.as_mut()
    }

    /// Reads a byte; `addr` is a bus address in `0x0E..=0x0F`.
    pub fn read(&self, addr: u32) -> u8 {
        let offset = (addr & 0xFFFF) as usize;
        match self.kind {
            SaveType::Sram => self.data[offset & 0x7FFF],
            SaveType::Flash64 | SaveType::Flash128 => {
                if self.id_mode && offset < 2 {
                    let id = if self.kind == SaveType::Flash128 {
                        SANYO_128K
                    } else {
                        PANASONIC_64K
                    };
                    id[offset]
                } else {
                    self.data[self.bank * BANK_SIZE + offset]
                }
            }
            SaveType::None | SaveType::Eeprom => 0xFF, // nothing answers
        }
    }

    /// Writes a byte; `addr` is a bus address in `0x0E..=0x0F`.
    pub fn write(&mut self, addr: u32, value: u8) {
        let offset = (addr & 0xFFFF) as usize;
        match self.kind {
            SaveType::Sram => {
                self.data[offset & 0x7FFF] = value;
                self.dirty = true;
            }
            SaveType::Flash64 | SaveType::Flash128 => self.flash_write(offset, value),
            SaveType::None | SaveType::Eeprom => {}
        }
    }

    fn flash_write(&mut self, offset: usize, value: u8) {
        let state = std::mem::replace(&mut self.flash, Flash::Ready);
        match (state, offset, value) {
            (Flash::Write, _, _) => {
                self.data[self.bank * BANK_SIZE + offset] = value;
                self.dirty = true;
            }
            (Flash::Bank, 0x0000, _) => {
                if self.kind == SaveType::Flash128 {
                    self.bank = usize::from(value & 1);
                }
            }
            (Flash::Ready, 0x5555, 0xAA) => self.flash = Flash::Unlock1,
            (Flash::Unlock1, 0x2AAA, 0x55) => self.flash = Flash::Unlock2,
            (Flash::Unlock2, 0x5555, command) => self.flash_command(command),
            // Sector erase: the command goes to the sector itself.
            (Flash::Unlock2, _, 0x30) if self.erase_armed => {
                self.erase_armed = false;
                let start = self.bank * BANK_SIZE + (offset & !(SECTOR_SIZE - 1));
                self.data[start..start + SECTOR_SIZE].fill(0xFF);
                self.dirty = true;
            }
            // Anything else ends the sequence (`F0` anywhere resets the chip).
            (_, _, 0xF0) => self.id_mode = false,
            _ => {}
        }
    }

    fn flash_command(&mut self, command: u8) {
        let erase_armed = std::mem::take(&mut self.erase_armed);
        match command {
            0x90 => self.id_mode = true,
            0xF0 => self.id_mode = false,
            0x80 => self.erase_armed = true,
            0x10 if erase_armed => {
                self.data.fill(0xFF);
                self.dirty = true;
            }
            0xA0 => self.flash = Flash::Write,
            0xB0 => self.flash = Flash::Bank,
            _ => warn_once!("unknown Flash command {command:#04X} ignored"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom_with(name: &[u8]) -> Vec<u8> {
        let mut rom = vec![0u8; 0x1000];
        rom[0x800..0x800 + name.len()].copy_from_slice(name);
        rom
    }

    #[test]
    fn detects_the_save_library_name() {
        assert_eq!(
            SaveType::detect(&rom_with(b"FLASH1M_V103")),
            SaveType::Flash128
        );
        assert_eq!(
            SaveType::detect(&rom_with(b"FLASH512_V131")),
            SaveType::Flash64
        );
        assert_eq!(
            SaveType::detect(&rom_with(b"FLASH_V126")),
            SaveType::Flash64
        );
        assert_eq!(SaveType::detect(&rom_with(b"SRAM_V113")), SaveType::Sram);
        assert_eq!(SaveType::detect(&rom_with(b"SRAM_F_V102")), SaveType::Sram);
        assert_eq!(
            SaveType::detect(&rom_with(b"EEPROM_V124")),
            SaveType::Eeprom
        );
        assert_eq!(SaveType::detect(&rom_with(b"nothing here")), SaveType::None);
    }

    /// The unlock sequence, then `command` to 5555.
    fn command(chip: &mut SaveChip, command: u8) {
        chip.write(0x0E00_5555, 0xAA);
        chip.write(0x0E00_2AAA, 0x55);
        chip.write(0x0E00_5555, command);
    }

    #[test]
    fn sram_is_plain_memory_repeating_every_32kb() {
        let mut chip = SaveChip::new(SaveType::Sram);
        assert_eq!(chip.read(0x0E00_0010), 0xFF, "blank");
        chip.write(0x0E00_0010, 0x42);
        assert_eq!(chip.read(0x0E00_8010), 0x42);
        assert!(chip.take_dirty());
        assert!(!chip.take_dirty(), "reported once");
    }

    #[test]
    fn flash_id_mode() {
        let mut chip = SaveChip::new(SaveType::Flash128);
        command(&mut chip, 0x90);
        assert_eq!([chip.read(0x0E00_0000), chip.read(0x0E00_0001)], SANYO_128K);
        command(&mut chip, 0xF0);
        assert_eq!(chip.read(0x0E00_0000), 0xFF, "back to the data");

        let mut chip = SaveChip::new(SaveType::Flash64);
        command(&mut chip, 0x90);
        assert_eq!(
            [chip.read(0x0E00_0000), chip.read(0x0E00_0001)],
            PANASONIC_64K
        );
    }

    #[test]
    fn flash_writes_need_the_command() {
        let mut chip = SaveChip::new(SaveType::Flash64);
        chip.write(0x0E00_1234, 0x12);
        assert_eq!(chip.read(0x0E00_1234), 0xFF, "a plain write does nothing");
        assert!(!chip.take_dirty());
        command(&mut chip, 0xA0);
        chip.write(0x0E00_1234, 0x12);
        assert_eq!(chip.read(0x0E00_1234), 0x12);
        assert!(chip.take_dirty());
        chip.write(0x0E00_1235, 0x34);
        assert_eq!(chip.read(0x0E00_1235), 0xFF, "one command, one byte");
    }

    #[test]
    fn flash_erases_a_sector_or_the_chip() {
        let mut chip = SaveChip::new(SaveType::Flash64);
        for at in [0x0E00_1000, 0x0E00_1FFF, 0x0E00_2000] {
            command(&mut chip, 0xA0);
            chip.write(at, 0);
        }
        command(&mut chip, 0x80);
        chip.write(0x0E00_5555, 0xAA);
        chip.write(0x0E00_2AAA, 0x55);
        chip.write(0x0E00_1000, 0x30); // sector 0x1000–0x1FFF
        assert_eq!(
            [
                chip.read(0x0E00_1000),
                chip.read(0x0E00_1FFF),
                chip.read(0x0E00_2000)
            ],
            [0xFF, 0xFF, 0]
        );

        command(&mut chip, 0x80);
        command(&mut chip, 0x10);
        assert_eq!(chip.read(0x0E00_2000), 0xFF);
    }

    #[test]
    fn erase_needs_the_80_first() {
        let mut chip = SaveChip::new(SaveType::Flash64);
        command(&mut chip, 0xA0);
        chip.write(0x0E00_0000, 0);
        command(&mut chip, 0x10);
        assert_eq!(chip.read(0x0E00_0000), 0);
    }

    #[test]
    fn flash_128kb_has_two_banks() {
        let mut chip = SaveChip::new(SaveType::Flash128);
        command(&mut chip, 0xB0);
        chip.write(0x0E00_0000, 1);
        command(&mut chip, 0xA0);
        chip.write(0x0E00_0042, 0x99);
        assert_eq!(chip.data()[BANK_SIZE + 0x42], 0x99, "landed in bank 1");
        command(&mut chip, 0xB0);
        chip.write(0x0E00_0000, 0);
        assert_eq!(chip.read(0x0E00_0042), 0xFF, "bank 0 untouched");
    }

    #[test]
    fn loading_checks_the_size() {
        let mut chip = SaveChip::new(SaveType::Sram);
        assert_eq!(
            chip.load(&[0; 100]),
            Err(SaveError::WrongSize {
                expected: 32 * 1024,
                found: 100
            })
        );
        let mut file = vec![0xFF; 32 * 1024];
        file[5] = 7;
        chip.load(&file).unwrap();
        assert_eq!(chip.read(0x0E00_0005), 7);
        assert!(!chip.take_dirty(), "loading isn't a change by the game");

        let mut none = SaveChip::new(SaveType::None);
        assert_eq!(none.load(&[]), Err(SaveError::NoSave(SaveType::None)));
    }
}
