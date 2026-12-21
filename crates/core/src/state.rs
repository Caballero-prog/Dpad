//! Save states: the whole GBA as a file, to go back to later.
//!
//! Everything that makes up the running game is in it, its own save too, but
//! not the ROM, which is only named by its hash, nor the sound on its way to
//! the host. The file is [`MAGIC`], [`VERSION`], a hash of the rest, the rest.
//!
//! A state only fits the Dpad it came from or one with the same [`VERSION`]:
//! the parts are stored as they are in memory (serde, in postcard's format).

use crate::Gba;
use std::fmt;

const MAGIC: [u8; 8] = *b"DPADSTAT";
/// Goes up whenever what is stored changes: a field added, removed, moved or
/// meaning something else. The test below notices most such changes.
const VERSION: u32 = 1;
const START: usize = 8 + 4 + 8;

/// Why a state can't be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateError {
    Damaged,
    /// Made by an older or newer Dpad.
    OtherVersion,
    OtherGame,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Damaged => "The save state is damaged",
            Self::OtherVersion => "The save state was made by another version of Dpad",
            Self::OtherGame => "The save state is of another game",
        })
    }
}

impl std::error::Error for StateError {}

/// A state that was read and checked, ready to load.
pub struct State(Gba);

impl State {
    /// The picture at that moment: 240×160 RGBA.
    pub fn frame(&self) -> &[u8] {
        self.0.frame()
    }

    /// The game's own save at that moment.
    pub fn save_data(&self) -> &[u8] {
        self.0.save_data()
    }
}

impl Gba {
    /// The game as it is now, as a file.
    pub fn save_state(&self) -> Vec<u8> {
        let mut file = vec![0; START];
        file = postcard::to_extend(self, file).expect("memory can always be written to");
        let hash = hash(&file[START..]);
        file[..8].copy_from_slice(&MAGIC);
        file[8..12].copy_from_slice(&VERSION.to_le_bytes());
        file[12..START].copy_from_slice(&hash.to_le_bytes());
        file
    }

    /// Reads and checks a file made by [`Gba::save_state`] for this game.
    pub fn read_state(&self, file: &[u8]) -> Result<State, StateError> {
        if file.len() < START || file[..8] != MAGIC {
            return Err(StateError::Damaged);
        }
        if file[8..12] != VERSION.to_le_bytes() {
            return Err(StateError::OtherVersion);
        }
        if file[12..START] != hash(&file[START..]).to_le_bytes() {
            return Err(StateError::Damaged);
        }
        let gba: Gba = postcard::from_bytes(&file[START..]).map_err(|_| StateError::Damaged)?;
        if gba.bus.cartridge().id != self.bus.cartridge().id {
            return Err(StateError::OtherGame);
        }
        Ok(State(gba))
    }

    /// Goes back to `state`. The sound goes on at the rate it has now. If the
    /// game's own save changes by it, [`Gba::take_save_dirty`] says so.
    pub fn load_state(&mut self, State(mut gba): State) {
        let rate = self.bus.apu.sample_rate();
        let changed = self.take_save_dirty() || gba.save_data() != self.save_data();
        gba.take_save_dirty();
        if changed {
            gba.bus.save.set_dirty();
        }
        gba.bus.cartridge_mut().take_rom(self.bus.cartridge_mut());
        *self = gba;
        self.set_sample_rate(rate);
    }
}

/// A simple, fixed hash (FNV-1a, but 8 bytes at a time): it finds damage and
/// tells games apart, nothing more.
pub(crate) fn hash(bytes: &[u8]) -> u64 {
    let start = 0xCBF2_9CE4_8422_2325 ^ bytes.len() as u64;
    bytes.chunks(8).fold(start, |hash, chunk| {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        let hash = (hash ^ u64::from_le_bytes(word)).wrapping_mul(0x0100_0000_01B3);
        hash ^ hash >> 32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ROM that only loops, and differs by `n`.
    fn gba(n: u8) -> Gba {
        let mut rom = vec![0; 0x200];
        rom[..4].copy_from_slice(&0xEAFF_FFFE_u32.to_le_bytes()); // b here
        rom[0xB2] = 0x96; // every GBA ROM has this
        rom[0x1FF] = n;
        Gba::new(rom).unwrap()
    }

    #[test]
    fn only_a_whole_state_of_this_game_and_version_is_read() {
        let mut game = gba(0);
        game.run_frame();
        let file = game.save_state();
        assert!(game.read_state(&file).is_ok());
        let error = |gba: &Gba, file: &[u8]| gba.read_state(file).err();
        assert_eq!(error(&gba(1), &file), Some(StateError::OtherGame));
        assert_eq!(error(&game, &[]), Some(StateError::Damaged));
        assert_eq!(
            error(&game, &file[..file.len() - 1]),
            Some(StateError::Damaged)
        );
        for at in [0, 12, START, file.len() / 2] {
            let mut damaged = file.clone();
            damaged[at] ^= 1;
            assert_eq!(error(&game, &damaged), Some(StateError::Damaged), "at {at}");
        }
        let mut newer = file;
        newer[8] += 1;
        assert_eq!(error(&game, &newer), Some(StateError::OtherVersion));
    }

    /// If this fails, what a state holds has changed: raise [`VERSION`], then
    /// put the new number here.
    #[test]
    fn what_a_state_holds_has_not_changed() {
        assert_eq!(
            (VERSION, hash(&gba(0).save_state())),
            (1, 0xC1B96427E4632DA4)
        );
    }
}
