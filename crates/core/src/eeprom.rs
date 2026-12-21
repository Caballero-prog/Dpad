//! The EEPROM save chip (GBATEK, "GBA Cart Backup EEPROM").
//!
//! A serial chip on the cartridge bus at `0x0D00_0000` (only the top 256
//! bytes of that area for 32 MB games). Games move one bit per 16-bit
//! access, almost always with DMA channel 3:
//!
//! | Request | Bits, first to last |
//! |---|---|
//! | Read | `1 1`, the block address, `0` |
//! | Write | `1 0`, the block address, 64 data bits, `0` |
//!
//! A read request is followed by 68 reads: 4 dummy bits, then the block's 64
//! bits. A block is 8 bytes. Every bit goes most significant first.
//!
//! **Size.** 512 bytes (64 blocks, 6-bit addresses) or 8 KB (1024 blocks,
//! 14-bit addresses of which 10 are used). The chip itself can't tell which
//! it is; the bus passes on the length of each DMA to it (`hint`): 9 or 73
//! bits mean 512 bytes, 17 or 81 mean 8 KB. Until then it assumes 8 KB.
//!
//! **Storage.** Always 8 KB inside, blocks in order, each block's bits most
//! significant first: the layout mGBA uses, so saves move between the two.
//! A 512-byte game uses the first 512 bytes. The file is as long as the one
//! loaded, or the chip's size if none was.
//!
//! Writes finish at once, so a game polling for "ready" (bit 0 = 1) gets it
//! straight away, as with the Flash chips.

use serde::{Deserialize, Serialize};

const FULL: usize = 8 * 1024;
const SMALL: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    /// 512 bytes, 6-bit addresses.
    Small,
    /// 8 KB, 14-bit addresses.
    Large,
}

impl Size {
    fn address_bits(self) -> u32 {
        match self {
            Size::Small => 6,
            Size::Large => 14,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Size::Small => SMALL,
            Size::Large => FULL,
        }
    }
}

/// Where a request has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum State {
    /// Waiting for the two request bits.
    Command { bits: u32, count: u32 },
    /// Taking the block address.
    Address {
        read: bool,
        address: u32,
        count: u32,
    },
    /// A write's 64 data bits.
    Data { address: u32, data: u64, count: u32 },
    /// The final `0` bit, then the read or write happens.
    Stop { read: bool, address: u32, data: u64 },
}

const IDLE: State = State::Command { bits: 0, count: 0 };

#[derive(Serialize, Deserialize)]
pub struct Eeprom {
    data: Box<[u8]>,
    size: Option<Size>,
    /// The length of the save file loaded, if any.
    loaded: Option<usize>,
    state: State,
    /// What reads give next: the bits left to send, most significant first.
    out: u64,
    out_left: u32,
    dirty: bool,
}

impl Eeprom {
    pub fn new() -> Self {
        Self {
            data: vec![0xFF; FULL].into_boxed_slice(),
            size: None,
            loaded: None,
            state: IDLE,
            out: 0,
            out_left: 0,
            dirty: false,
        }
    }

    /// The save's bytes, as long as the file it came from (or the chip).
    pub fn data(&self) -> &[u8] {
        let len = self
            .loaded
            .unwrap_or(self.size.unwrap_or(Size::Large).bytes());
        &self.data[..len.min(FULL)]
    }

    /// Takes a save file: 512 bytes or 8 KB.
    pub fn load(&mut self, bytes: &[u8]) -> Result<(), usize> {
        if bytes.len() != SMALL && bytes.len() != FULL {
            return Err(FULL);
        }
        self.data[..bytes.len()].copy_from_slice(bytes);
        self.loaded = Some(bytes.len());
        if self.size.is_none() && bytes.len() == SMALL {
            self.size = Some(Size::Small);
        }
        self.dirty = false;
        Ok(())
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// A DMA is about to move `count` bits to the chip: its length gives the
    /// chip's size.
    pub fn hint(&mut self, count: u32) {
        match count {
            9 | 73 => self.size = Some(Size::Small),
            17 | 81 => self.size = Some(Size::Large),
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn size(&self) -> Option<Size> {
        self.size
    }

    /// The next bit a read gives, without taking it (the debugger).
    pub fn peek(&self) -> u16 {
        match self.out_left {
            65.. => 0, // the 4 dummy bits
            1..=64 => ((self.out >> (self.out_left - 1)) & 1) as u16,
            0 => 1, // ready
        }
    }

    /// A 16-bit read: the next bit of a block being read, or 1 ("ready").
    pub fn read(&mut self) -> u16 {
        let bit = self.peek();
        self.out_left = self.out_left.saturating_sub(1);
        bit
    }

    /// A 16-bit write: bit 0 is the next bit of a request.
    pub fn write(&mut self, value: u16) {
        let bit = u32::from(value & 1);
        let address_bits = self.size.unwrap_or(Size::Large).address_bits();
        self.state = match self.state {
            State::Command { bits, count } => {
                let bits = bits << 1 | bit;
                match count + 1 {
                    1 if bits == 1 => State::Command { bits, count: 1 },
                    1 => IDLE, // requests start with 1
                    _ => State::Address {
                        read: bits == 0b11,
                        address: 0,
                        count: 0,
                    },
                }
            }
            State::Address {
                read,
                address,
                count,
            } => {
                let address = address << 1 | bit;
                match (count + 1 < address_bits, read) {
                    (true, _) => State::Address {
                        read,
                        address,
                        count: count + 1,
                    },
                    (false, true) => State::Stop {
                        read,
                        address,
                        data: 0,
                    },
                    (false, false) => State::Data {
                        address,
                        data: 0,
                        count: 0,
                    },
                }
            }
            State::Data {
                address,
                data,
                count,
            } => {
                let data = data << 1 | u64::from(bit);
                if count + 1 < 64 {
                    State::Data {
                        address,
                        data,
                        count: count + 1,
                    }
                } else {
                    State::Stop {
                        read: false,
                        address,
                        data,
                    }
                }
            }
            State::Stop {
                read,
                address,
                data,
            } => {
                let block = self.block(address);
                if read {
                    let bytes: [u8; 8] = self.data[block..block + 8].try_into().unwrap();
                    self.out = u64::from_be_bytes(bytes); // 4 dummy zeros come first
                    self.out_left = 68;
                } else {
                    self.data[block..block + 8].copy_from_slice(&data.to_be_bytes());
                    self.dirty = true;
                }
                IDLE
            }
        };
    }

    /// Where block `address` starts in the data.
    fn block(&self, address: u32) -> usize {
        let blocks = self.size.unwrap_or(Size::Large).bytes() / 8;
        (address as usize % blocks) * 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends `count` bits of `value`, most significant first.
    fn send(chip: &mut Eeprom, value: u64, count: u32) {
        for i in (0..count).rev() {
            chip.write(((value >> i) & 1) as u16);
        }
    }

    fn write_block(chip: &mut Eeprom, address: u32, data: u64, address_bits: u32) {
        send(chip, 0b10, 2);
        send(chip, u64::from(address), address_bits);
        send(chip, data, 64);
        send(chip, 0, 1);
    }

    fn read_block(chip: &mut Eeprom, address: u32, address_bits: u32) -> u64 {
        send(chip, 0b11, 2);
        send(chip, u64::from(address), address_bits);
        send(chip, 0, 1);
        let mut value = 0;
        for i in 0..68 {
            let bit = chip.read();
            if i < 4 {
                assert_eq!(bit, 0, "dummy bit {i}");
            } else {
                value = value << 1 | u64::from(bit);
            }
        }
        value
    }

    #[test]
    fn a_block_written_reads_back_at_8kb() {
        let mut chip = Eeprom::new();
        chip.hint(81);
        write_block(&mut chip, 0x3FF, 0x0123_4567_89AB_CDEF, 14);
        assert!(chip.take_dirty());
        chip.hint(17);
        assert_eq!(read_block(&mut chip, 0x3FF, 14), 0x0123_4567_89AB_CDEF);
        // Stored as mGBA stores it: the block's bits in order.
        assert_eq!(&chip.data()[0x3FF * 8..0x3FF * 8 + 2], &[0x01, 0x23]);
        assert_eq!(chip.data().len(), 8192);
    }

    #[test]
    fn a_block_written_reads_back_at_512_bytes() {
        let mut chip = Eeprom::new();
        chip.hint(73);
        assert_eq!(chip.size(), Some(Size::Small));
        write_block(&mut chip, 63, 0xFEED_FACE_0000_0001, 6);
        chip.hint(9);
        assert_eq!(read_block(&mut chip, 63, 6), 0xFEED_FACE_0000_0001);
        assert_eq!(read_block(&mut chip, 0, 6), u64::MAX, "blank");
        assert_eq!(chip.data().len(), 512);
    }

    #[test]
    fn ready_after_a_write_and_between_requests() {
        let mut chip = Eeprom::new();
        assert_eq!(chip.read(), 1);
        write_block(&mut chip, 1, 0, 14);
        assert_eq!(chip.read(), 1);
    }

    #[test]
    fn the_size_comes_from_the_dma_length_or_the_file() {
        let mut chip = Eeprom::new();
        chip.hint(17);
        assert_eq!(chip.size(), Some(Size::Large));
        let mut chip = Eeprom::new();
        chip.load(&[0xAB; 512]).unwrap();
        assert_eq!(chip.size(), Some(Size::Small));
        assert_eq!(chip.data(), &[0xAB; 512]);
        assert_eq!(Eeprom::new().load(&[0; 100]), Err(8192));
    }

    #[test]
    fn an_8kb_file_from_another_emulator_works_for_a_512_byte_game() {
        let mut chip = Eeprom::new();
        let mut file = vec![0u8; 8192];
        file[8..16].copy_from_slice(&7u64.to_be_bytes());
        chip.load(&file).unwrap();
        chip.hint(9);
        assert_eq!(read_block(&mut chip, 1, 6), 7);
        assert_eq!(chip.data().len(), 8192, "written back as long as it came");
    }
}
