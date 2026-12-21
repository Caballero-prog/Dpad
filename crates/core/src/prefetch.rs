//! The cartridge read-ahead ("prefetch", `WAITCNT` bit 14).
//!
//! While a game runs from the cartridge and the CPU is busy with something
//! else (other memory, internal cycles), the GBA already reads the
//! instructions that follow into a small buffer, 8 halfwords long. An
//! instruction waiting there costs 1 cycle instead of the cartridge's speed;
//! one still being read costs only the cycles it has left.
//!
//! A jump elsewhere, or data read from the cartridge, stops the read-ahead;
//! the next instruction read from the cartridge starts it again.
//!
//! This only counts time: the instructions themselves are read from the ROM
//! as usual. Checked against a real GBA in `tests/timing.rs`.

use crate::waitstates::{Access, WaitStates, Width};
use serde::{Deserialize, Serialize};

/// The buffer's size in bytes.
const SIZE: u32 = 16;

/// Nothing is read ahead while `active` is off.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Prefetch {
    active: bool,
    /// The first instruction in the buffer (or, if it is empty, being read).
    head: u32,
    /// The instruction being read: those from `head` up to here are waiting.
    reading: u32,
    /// The cycles it still needs; 0 while the buffer is full.
    left: u32,
    /// The size of an instruction: 4 bytes in ARM, 2 in Thumb.
    size: u32,
}

impl Prefetch {
    /// Starts reading what follows the instruction at `addr`.
    pub fn start(&mut self, addr: u32, width: Width, waits: &WaitStates) {
        self.active = true;
        self.size = if width == Width::Word { 4 } else { 2 };
        self.head = addr.wrapping_add(self.size);
        self.reading = self.head;
        self.left = self.cost(waits);
    }

    /// Stops and empties the buffer. Says whether that costs the CPU a cycle:
    /// it does when a halfword is in its last cycle, which must finish first.
    pub fn stop(&mut self, waits: &WaitStates) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        self.left == 1 || self.size == 4 && self.left == self.cost(waits) / 2 + 1
    }

    /// The CPU wants the instruction at `addr`: the cycles it must wait for
    /// it, or `None` if it isn't in the buffer or on its way.
    pub fn take(&mut self, addr: u32, width: Width, waits: &WaitStates) -> Option<u32> {
        let size = if width == Width::Word { 4 } else { 2 };
        if !self.active || addr != self.head || size != self.size {
            return None;
        }
        self.head = addr.wrapping_add(size);
        if addr == self.reading {
            return Some(self.left);
        }
        if self.left == 0 {
            self.left = self.cost(waits); // no longer full: read on
        }
        Some(1)
    }

    /// Reads on while `cycles` pass.
    pub fn run(&mut self, mut cycles: u32, waits: &WaitStates) {
        if !self.active {
            return;
        }
        while self.left > 0 {
            if cycles < self.left {
                self.left -= cycles;
                return;
            }
            cycles -= self.left;
            self.reading = self.reading.wrapping_add(self.size);
            let full = self.reading.wrapping_sub(self.head) >= SIZE;
            self.left = if full { 0 } else { self.cost(waits) };
        }
    }

    /// What reading the instruction at `reading` costs.
    fn cost(&self, waits: &WaitStates) -> u32 {
        let width = if self.size == 4 {
            Width::Word
        } else {
            Width::Half
        };
        waits.cycles(self.reading, width, Access::Seq)
    }
}
