//! Memory wait states: what each memory access costs, in CPU cycles.
//!
//! The rules (GBATEK, "GBA Memory Map" and "WAITCNT"):
//! - An access costs 1 cycle plus the region's wait states.
//! - **Non-sequential** (N): the first access to a new address. **Sequential**
//!   (S): the next address straight after the previous access. On the
//!   cartridge, S is cheaper.
//! - Regions on a 16-bit bus (EWRAM, palette, VRAM, cartridge ROM) need two
//!   trips for a 32-bit access: a 32-bit N costs N + S, a 32-bit S costs 2 S.
//! - The cartridge speeds are set by the game through `WAITCNT`. The ROM is
//!   mirrored three times (wait state 0, 1, 2) with separate speeds.
//! - The cartridge counts sequential accesses in 128 KB blocks: the first
//!   access of a block is always non-sequential.
//!
//! The cartridge's read-ahead (`WAITCNT` bit 14) is in `prefetch.rs`.
//!
//! Not yet: the extra cycle when the CPU and the screen use palette/VRAM/OAM
//! at once.

#![allow(dead_code)] // Sequential access is first used by the CPU (milestone 2).

use serde::{Deserialize, Serialize};

/// Whether an access follows straight on from the previous one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    NonSeq,
    Seq,
}

/// Access size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Byte,
    Half,
    Word,
}

/// Wait states for the cartridge regions and SRAM, picked by `WAITCNT` bits.
const ROM_N_WAITS: [u8; 4] = [4, 3, 2, 8]; // also SRAM
const WS0_S_WAITS: [u8; 2] = [2, 1];
const WS1_S_WAITS: [u8; 2] = [4, 1];
const WS2_S_WAITS: [u8; 2] = [8, 1];

/// Cycle costs per region (address bits 24–27), refreshed when `WAITCNT`
/// changes so a lookup is just an array index.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitStates {
    n16: [u8; 16],
    s16: [u8; 16],
    n32: [u8; 16],
    s32: [u8; 16],
    prefetch: bool,
}

impl Default for WaitStates {
    fn default() -> Self {
        Self::new()
    }
}

impl WaitStates {
    /// The speeds at power-on (`WAITCNT` = 0).
    pub fn new() -> Self {
        let mut w = Self {
            n16: [1; 16],
            s16: [1; 16],
            n32: [1; 16],
            s32: [1; 16],
            prefetch: false,
        };
        w.set_waitcnt(0);
        w
    }

    /// Recomputes the table from a new `WAITCNT` value.
    pub fn set_waitcnt(&mut self, waitcnt: u16) {
        self.prefetch = waitcnt & 1 << 14 != 0;
        // Built-in memory: fixed speeds. BIOS, IWRAM, I/O and OAM stay at 1.
        self.set_region(0x2, 3, 3); // EWRAM: 2 wait states, 16-bit bus
        self.set_region(0x5, 1, 1); // palette: 16-bit bus
        self.set_region(0x6, 1, 1); // VRAM: 16-bit bus
        for region in [0x0, 0x1, 0x3, 0x4, 0x7] {
            self.n16[region] = 1;
            self.s16[region] = 1;
            self.n32[region] = 1;
            self.s32[region] = 1;
        }

        // Cartridge ROM, three mirrors with their own speeds.
        let field = |shift: u16, len: u16| usize::from((waitcnt >> shift) & ((1 << len) - 1));
        let roms = [
            (0x8, ROM_N_WAITS[field(2, 2)], WS0_S_WAITS[field(4, 1)]),
            (0xA, ROM_N_WAITS[field(5, 2)], WS1_S_WAITS[field(7, 1)]),
            (0xC, ROM_N_WAITS[field(8, 2)], WS2_S_WAITS[field(10, 1)]),
        ];
        for (region, n_waits, s_waits) in roms {
            self.set_region(region, 1 + n_waits, 1 + s_waits);
            self.set_region(region + 1, 1 + n_waits, 1 + s_waits);
        }

        // SRAM / Flash: an 8-bit bus with one speed for every access.
        let sram = 1 + ROM_N_WAITS[field(0, 2)];
        for region in [0xE, 0xF] {
            self.n16[region] = sram;
            self.s16[region] = sram;
            self.n32[region] = sram;
            self.s32[region] = sram;
        }
    }

    /// Whether the cartridge reads ahead.
    pub fn prefetch(&self) -> bool {
        self.prefetch
    }

    /// Sets a 16-bit-bus region from its 16-bit N and S costs.
    fn set_region(&mut self, region: usize, n: u8, s: u8) {
        self.n16[region] = n;
        self.s16[region] = s;
        self.n32[region] = n + s;
        self.s32[region] = s + s;
    }

    /// The cost of one access, in cycles.
    pub fn cycles(&self, addr: u32, width: Width, access: Access) -> u32 {
        let region = (addr >> 24) as usize;
        if region >= 16 {
            return 1; // unmapped: nothing answers, the bus still takes a cycle
        }
        let is_rom = (0x8..=0xD).contains(&region);
        let access = if is_rom && addr & 0x1_FFFF == 0 {
            Access::NonSeq
        } else {
            access
        };
        let table = match (width, access) {
            (Width::Word, Access::NonSeq) => &self.n32,
            (Width::Word, Access::Seq) => &self.s32,
            (_, Access::NonSeq) => &self.n16,
            (_, Access::Seq) => &self.s16,
        };
        u32::from(table[region])
    }
}

#[cfg(test)]
mod tests {
    use super::Access::{NonSeq, Seq};
    use super::Width::{Byte, Half, Word};
    use super::*;

    #[test]
    fn built_in_memory_costs() {
        let w = WaitStates::new();
        // IWRAM: 32-bit bus, no wait states.
        assert_eq!(w.cycles(0x0300_0000, Word, NonSeq), 1);
        // EWRAM: 16-bit bus, 2 wait states.
        assert_eq!(w.cycles(0x0200_0000, Half, NonSeq), 3);
        assert_eq!(w.cycles(0x0200_0000, Word, NonSeq), 6);
        assert_eq!(w.cycles(0x0200_0004, Word, Seq), 6);
        // Palette and VRAM: 16-bit bus, no wait states.
        assert_eq!(w.cycles(0x0500_0000, Half, NonSeq), 1);
        assert_eq!(w.cycles(0x0600_0000, Word, NonSeq), 2);
        // OAM: 32-bit bus.
        assert_eq!(w.cycles(0x0700_0000, Word, NonSeq), 1);
    }

    #[test]
    fn cartridge_at_power_on() {
        // WAITCNT = 0: wait state 0 is 4 (N) / 2 (S).
        let w = WaitStates::new();
        assert_eq!(w.cycles(0x0800_0100, Half, NonSeq), 5);
        assert_eq!(w.cycles(0x0800_0100, Half, Seq), 3);
        assert_eq!(w.cycles(0x0800_0100, Word, NonSeq), 8); // N + S
        assert_eq!(w.cycles(0x0800_0100, Word, Seq), 6); // S + S
        // Byte reads cost the same as halfwords.
        assert_eq!(w.cycles(0x0800_0101, Byte, NonSeq), 5);
        // Wait state 2's mirror has a slow S (8).
        assert_eq!(w.cycles(0x0C00_0100, Half, Seq), 9);
        // SRAM: 4 wait states for everything.
        assert_eq!(w.cycles(0x0E00_0000, Byte, NonSeq), 5);
    }

    #[test]
    fn cartridge_after_typical_waitcnt() {
        // 0x4317 is what most commercial games write first: wait state 0 at
        // 3 (N) / 1 (S), SRAM at 8, prefetch on.
        let mut w = WaitStates::new();
        w.set_waitcnt(0x4317);
        assert_eq!(w.cycles(0x0800_0100, Half, NonSeq), 4);
        assert_eq!(w.cycles(0x0800_0100, Half, Seq), 2);
        assert_eq!(w.cycles(0x0800_0100, Word, NonSeq), 6);
        assert_eq!(w.cycles(0x0800_0100, Word, Seq), 4);
        // The 0x09 half of the mirror follows the same setting.
        assert_eq!(w.cycles(0x0900_0100, Half, Seq), 2);
        assert_eq!(w.cycles(0x0E00_0000, Byte, NonSeq), 9);
        // Built-in memory doesn't change.
        assert_eq!(w.cycles(0x0200_0000, Word, NonSeq), 6);
    }

    #[test]
    fn start_of_a_128kb_block_is_never_sequential() {
        let w = WaitStates::new();
        assert_eq!(w.cycles(0x0802_0000, Half, Seq), 5); // forced N
        assert_eq!(w.cycles(0x0802_0002, Half, Seq), 3);
        // Only the cartridge works this way.
        assert_eq!(w.cycles(0x0202_0000, Half, Seq), 3);
    }

    #[test]
    fn unmapped_costs_one_cycle() {
        let w = WaitStates::new();
        assert_eq!(w.cycles(0x1000_0000, Word, NonSeq), 1);
        assert_eq!(w.cycles(0xFFFF_FFFC, Word, NonSeq), 1);
    }
}
