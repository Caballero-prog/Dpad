//! The four DMA channels (GBATEK, "DMA Transfers").
//!
//! A DMA copies a block of halfwords or words without the CPU, which stops
//! while it runs. Registers, per channel `i` at `0x0400_00B0 + 12i`:
//! - `DMAxSAD`, `DMAxDAD`: source and destination (write-only).
//! - `DMAxCNT_L`: how many units to copy (write-only; 0 means the maximum).
//! - `DMAxCNT_H`: bits 5–6 destination step (increment, decrement, fixed,
//!   increment and reload), bits 7–8 source step, bit 9 repeat, bit 10 words
//!   instead of halfwords, bits 12–13 when to start (immediately, VBlank,
//!   HBlank, special), bit 14 IRQ at the end, bit 15 enable.
//!
//! Starting a channel (enable going from 0 to 1) copies the registers into
//! internal ones; the transfer then runs from those. A channel set to wait
//! for VBlank or HBlank runs each time that happens until it is switched off
//! (repeat) or once (no repeat).
//!
//! This module keeps the channels' state and decides when they run;
//! [`crate::bus::Bus::run_dma`] does the copying, which needs the bus's timed
//! reads and writes.
//!
//! **Sound FIFO** (channels 1–2 set to the special start): the channel runs
//! when the Direct Sound queue at its destination (`FIFO_A` or `FIFO_B`) is
//! half empty ([`Dma::request_fifo`]). Such a transfer is always 4 words to
//! a fixed address, whatever the count, size and destination step say.
//!
//! Not planned: video capture (channel 3's special start), the cartridge
//! DRQ bit, and one channel interrupting another mid-transfer (each runs to
//! the end, lowest channel first).

use serde::{Deserialize, Serialize};

/// When a channel starts (`DMAxCNT_H` bits 12–13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    Immediate,
    VBlank,
    HBlank,
    /// Sound FIFO for channels 1–2, video capture for channel 3.
    Special,
}

// DMAxCNT_H bits.
const REPEAT: u16 = 1 << 9;
const WORDS: u16 = 1 << 10;
const IRQ_ON: u16 = 1 << 14;
const ENABLE: u16 = 1 << 15;

/// Address bits each channel can use: channel 0 can't reach the cartridge,
/// and only channel 3 can write to it.
const SOURCE_MASK: [u32; 4] = [0x07FF_FFFF, 0x0FFF_FFFF, 0x0FFF_FFFF, 0x0FFF_FFFF];
const DEST_MASK: [u32; 4] = [0x07FF_FFFF, 0x07FF_FFFF, 0x07FF_FFFF, 0x0FFF_FFFF];
/// The largest count: what a count of 0 means.
const MAX_COUNT: [u32; 4] = [0x4000, 0x4000, 0x4000, 0x1_0000];
/// Bits of `DMAxCNT_H` that exist (bit 11, cartridge DRQ, only on channel 3).
const CONTROL_MASK: [u16; 4] = [0xF7E0, 0xF7E0, 0xF7E0, 0xFFE0];

/// How an address moves after each unit (`DMAxCNT_H` bits 5–6 and 7–8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Increment,
    Decrement,
    Fixed,
    /// Increment, and back to the register's address when a repeat starts
    /// (destination only; for the source this setting is "prohibited" and
    /// treated as increment).
    IncrementReload,
}

impl Step {
    fn from_bits(bits: u16) -> Self {
        match bits & 3 {
            0 => Step::Increment,
            1 => Step::Decrement,
            2 => Step::Fixed,
            _ => Step::IncrementReload,
        }
    }

    /// The change to the address after one unit of `size` bytes.
    pub fn delta(self, size: u32) -> u32 {
        match self {
            Step::Increment | Step::IncrementReload => size,
            Step::Decrement => size.wrapping_neg(),
            Step::Fixed => 0,
        }
    }
}

/// One channel's registers and internal state.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Channel {
    /// The registers as the game wrote them.
    pub source_reg: u32,
    pub dest_reg: u32,
    pub count_reg: u16,
    pub control: u16,
    /// Where the transfer is: copied from the registers at start.
    pub source: u32,
    pub dest: u32,
    pub count: u32,
}

impl Channel {
    pub fn enabled(&self) -> bool {
        self.control & ENABLE != 0
    }

    pub fn timing(&self) -> Timing {
        match (self.control >> 12) & 3 {
            0 => Timing::Immediate,
            1 => Timing::VBlank,
            2 => Timing::HBlank,
            _ => Timing::Special,
        }
    }

    pub fn words(&self) -> bool {
        self.control & WORDS != 0
    }

    pub fn source_step(&self) -> Step {
        Step::from_bits(self.control >> 7)
    }

    pub fn dest_step(&self) -> Step {
        Step::from_bits(self.control >> 5)
    }

    pub fn irq(&self) -> bool {
        self.control & IRQ_ON != 0
    }
}

#[derive(Serialize, Deserialize)]
pub struct Dma {
    pub channels: [Channel; 4],
    /// Channels waiting to run, one bit each.
    pending: u8,
}

impl Dma {
    pub fn new() -> Self {
        Self {
            channels: [Channel::default(); 4],
            pending: 0,
        }
    }

    /// `DMAxCNT_H` writes. Starting a channel loads its internal addresses
    /// and count; an immediate one runs before the CPU's next instruction.
    pub fn write_control(&mut self, i: usize, value: u16) {
        let c = &mut self.channels[i];
        let was_enabled = c.enabled();
        c.control = value & CONTROL_MASK[i];
        if !c.enabled() {
            self.pending &= !(1 << i);
            return;
        }
        if was_enabled {
            return;
        }
        c.source = c.source_reg & SOURCE_MASK[i];
        c.dest = c.dest_reg & DEST_MASK[i];
        c.count = Self::count_of(i, c.count_reg);
        match c.timing() {
            Timing::Immediate => self.pending |= 1 << i,
            Timing::Special if i == 0 => {
                warn_once!("DMA 0 set to the special start, which it doesn't have")
            }
            Timing::Special if i == 3 => warn_once!("DMA 3 video capture is not emulated"),
            _ => {}
        }
    }

    fn count_of(i: usize, count_reg: u16) -> u32 {
        let mask = MAX_COUNT[i] - 1;
        match u32::from(count_reg) & mask {
            0 => MAX_COUNT[i],
            n => n,
        }
    }

    /// VBlank or HBlank started: every enabled channel waiting for it runs.
    pub fn trigger(&mut self, timing: Timing) {
        for (i, c) in self.channels.iter().enumerate() {
            if c.enabled() && c.timing() == timing {
                self.pending |= 1 << i;
            }
        }
    }

    /// The Direct Sound queue at `fifo_addr` wants refilling: channels 1–2
    /// set to the special start and pointed at it run.
    pub fn request_fifo(&mut self, fifo_addr: u32) {
        for i in 1..=2 {
            let c = &self.channels[i];
            if c.enabled()
                && c.timing() == Timing::Special
                && c.dest_reg & DEST_MASK[i] == fifo_addr
            {
                self.pending |= 1 << i;
            }
        }
    }

    /// Whether channel `i` is a sound FIFO refill.
    pub fn is_fifo(&self, i: usize) -> bool {
        (i == 1 || i == 2) && self.channels[i].timing() == Timing::Special
    }

    /// The channel to run next: the lowest-numbered one waiting.
    pub fn next_pending(&self) -> Option<usize> {
        (self.pending != 0).then(|| self.pending.trailing_zeros() as usize)
    }

    /// Channel `i` finished its block (the bus has stored where it got to).
    /// A repeating channel that waits for VBlank or HBlank stays enabled,
    /// with its count (and, if asked, its destination) loaded again; anything
    /// else switches off. Returns whether to request the channel's IRQ.
    pub fn finished(&mut self, i: usize) -> bool {
        self.pending &= !(1 << i);
        let c = &mut self.channels[i];
        if c.control & REPEAT != 0 && c.timing() != Timing::Immediate {
            c.count = Self::count_of(i, c.count_reg);
            if c.dest_step() == Step::IncrementReload {
                c.dest = c.dest_reg & DEST_MASK[i];
            }
        } else {
            c.control &= !ENABLE;
        }
        c.irq()
    }
}

#[cfg(test)]
mod tests {
    //! Transfers through the bus: what is copied and what it costs.

    use crate::bus::{Bus, irq};
    use crate::cartridge::{Cartridge, test_rom};
    use crate::waitstates::Access::NonSeq;

    const IWRAM: u32 = 0x0300_0000;
    const EWRAM: u32 = 0x0200_0000;

    fn bus() -> Bus {
        let mut rom = test_rom(0x400);
        for (i, b) in rom[0x100..0x110].iter_mut().enumerate() {
            *b = i as u8;
        }
        Bus::new(Cartridge::new(rom).unwrap())
    }

    /// Writes channel `i`'s registers, as a game does (control last).
    fn setup(b: &mut Bus, i: u32, source: u32, dest: u32, count: u16, control: u16) {
        let base = 0x0400_00B0 + 12 * i;
        b.write32(base, source, NonSeq);
        b.write32(base + 4, dest, NonSeq);
        b.write32(
            base + 8,
            u32::from(count) | u32::from(control) << 16,
            NonSeq,
        );
    }

    /// Runs the pending DMAs; returns the cycles they took.
    fn run(b: &mut Bus) -> u64 {
        let before = b.now();
        b.run_dma();
        b.now() - before
    }

    const ENABLE: u16 = 1 << 15;
    const WORDS: u16 = 1 << 10;

    #[test]
    fn immediate_word_copy_and_its_cost() {
        let mut b = bus();
        for i in 0..4 {
            b.write32(IWRAM + 4 * i, 0x1111_1111 * (i + 1), NonSeq);
        }
        setup(&mut b, 3, IWRAM, IWRAM + 0x100, 4, ENABLE | WORDS);
        assert!(b.dma_active());
        // 2 internal cycles, then 4 reads and 4 writes of 1 cycle each.
        assert_eq!(run(&mut b), 2 + 8);
        for i in 0..4 {
            assert_eq!(b.peek32(IWRAM + 0x100 + 4 * i), 0x1111_1111 * (i + 1));
        }
        assert!(!b.dma_active());
        assert_eq!(b.peek16(0x0400_00DE) & ENABLE, 0, "switched itself off");
    }

    #[test]
    fn rom_reads_cost_n_then_s() {
        let mut b = bus();
        setup(&mut b, 3, 0x0800_0100, IWRAM, 4, ENABLE);
        // At power-on ROM halfwords cost 5 (N) and 3 (S); IWRAM costs 1.
        // 2 internal + first pair (5 + 1) + 3 more pairs (3 + 1).
        assert_eq!(run(&mut b), 2 + 6 + 3 * 4);
        assert_eq!(b.peek16(IWRAM), 0x0100);
        assert_eq!(b.peek16(IWRAM + 6), 0x0706);
    }

    #[test]
    fn source_and_destination_steps() {
        let mut b = bus();
        for i in 0..3 {
            b.write16(EWRAM + 2 * i, 0xA0 + i as u16, NonSeq);
        }
        // Source decrements from the third halfword, destination is fixed:
        // the last value written wins.
        setup(&mut b, 0, EWRAM + 4, IWRAM, 3, ENABLE | 1 << 7 | 2 << 5);
        run(&mut b);
        assert_eq!(b.peek16(IWRAM), 0xA0);
        assert_eq!(b.peek16(IWRAM + 2), 0, "the destination never moved");

        // Fixed source, decrementing destination: a fill, downwards.
        setup(
            &mut b,
            1,
            EWRAM + 2,
            IWRAM + 0x24,
            3,
            ENABLE | 2 << 7 | 1 << 5,
        );
        run(&mut b);
        assert_eq!(
            [
                b.peek16(IWRAM + 0x20),
                b.peek16(IWRAM + 0x22),
                b.peek16(IWRAM + 0x24)
            ],
            [0xA1; 3]
        );
        assert_eq!(b.peek16(IWRAM + 0x1E), 0);
    }

    #[test]
    fn rom_sources_always_increment() {
        let mut b = bus();
        setup(&mut b, 3, 0x0800_0100, IWRAM, 2, ENABLE | 2 << 7); // "fixed"
        run(&mut b);
        assert_eq!([b.peek16(IWRAM), b.peek16(IWRAM + 2)], [0x0100, 0x0302]);
    }

    #[test]
    fn count_zero_means_the_maximum() {
        let mut b = bus();
        b.write16(EWRAM, 0x5A5A, NonSeq);
        // Channel 0's maximum is 0x4000 halfwords: a 32 KB fill of IWRAM.
        setup(&mut b, 0, EWRAM, IWRAM, 0, ENABLE | 2 << 7);
        run(&mut b);
        assert_eq!(b.peek16(IWRAM + 0x7FFE), 0x5A5A);
    }

    #[test]
    fn hblank_dma_waits_and_repeats_with_a_reloaded_destination() {
        let mut b = bus();
        b.write16(EWRAM, 0x1234, NonSeq);
        let control = ENABLE | 1 << 9 | 2 << 12 | 3 << 5 | 2 << 7; // repeat, HBlank, reload, fixed
        setup(&mut b, 2, EWRAM, IWRAM, 2, control);
        assert!(!b.dma_active(), "waits for HBlank");

        for _ in 0..2 {
            b.dma.trigger(super::Timing::HBlank);
            run(&mut b);
            assert_eq!(b.peek32(IWRAM), 0x1234_1234);
            assert_eq!(
                b.peek16(IWRAM + 4),
                0,
                "the destination went back each time"
            );
            assert_ne!(b.peek16(0x0400_00D2) & ENABLE, 0, "still enabled");
        }
    }

    #[test]
    fn irq_at_the_end_when_asked() {
        let mut b = bus();
        setup(&mut b, 1, EWRAM, IWRAM, 1, ENABLE | 1 << 14);
        b.write16(0x0400_0200, irq::DMA0 << 1, NonSeq); // IE
        run(&mut b);
        assert!(b.interrupt_waiting());
    }

    #[test]
    fn switching_off_before_the_start_cancels() {
        let mut b = bus();
        b.write16(EWRAM, 0x7777, NonSeq);
        setup(&mut b, 3, EWRAM, IWRAM, 1, ENABLE);
        b.write16(0x0400_00DE, 0, NonSeq);
        assert!(!b.dma_active());
        assert_eq!(b.peek16(IWRAM), 0);
    }

    #[test]
    fn bios_sources_read_the_last_dma_value() {
        let mut b = bus();
        b.write32(EWRAM, 0xCAFE_F00D, NonSeq);
        setup(&mut b, 3, EWRAM, IWRAM, 1, ENABLE | WORDS);
        run(&mut b);
        setup(&mut b, 3, 0x0000_0100, IWRAM + 4, 1, ENABLE | WORDS);
        run(&mut b);
        assert_eq!(b.peek32(IWRAM + 4), 0xCAFE_F00D);
    }

    #[test]
    fn address_registers_read_as_zero_and_control_reads_back() {
        let mut b = bus();
        setup(&mut b, 1, EWRAM, IWRAM, 4, 1 << 12 | 1 << 9); // VBlank, repeat, not enabled
        assert_eq!(b.peek32(0x0400_00BC), 0);
        assert_eq!(b.peek16(0x0400_00C4), 0);
        assert_eq!(b.peek16(0x0400_00C6), 1 << 12 | 1 << 9);
    }
}
