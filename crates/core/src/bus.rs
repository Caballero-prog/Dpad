//! The bus: everything the CPU can reach, by address.
//!
//! | Address | Region | Size | Mirrored every |
//! |---|---|---|---|
//! | `0x0000_0000` | BIOS (built in: only the IRQ stub, see [`built_in_bios`]) | 16 KB | |
//! | `0x0200_0000` | EWRAM (on-board work RAM) | 256 KB | 256 KB |
//! | `0x0300_0000` | IWRAM (in-chip work RAM) | 32 KB | 32 KB |
//! | `0x0400_0000` | I/O registers | 1 KB | |
//! | `0x0500_0000` | Palette RAM | 1 KB | 1 KB |
//! | `0x0600_0000` | VRAM | 96 KB | 128 KB (last 32 KB repeat the 32 KB before) |
//! | `0x0700_0000` | OAM (sprite attributes) | 1 KB | 1 KB |
//! | `0x0800_0000` | Cartridge ROM, wait states 0 / 1 / 2 at `0x08`, `0x0A`, `0x0C` | ≤ 32 MB | |
//! | `0x0E00_0000` | Cartridge save chip: SRAM or Flash ([`crate::save`]) | ≤ 128 KB | 64 KB |
//!
//! EEPROM saves sit at `0x0D00_0000` instead ([`crate::eeprom`]; for 32 MB
//! games only its top 256 bytes), and the clock's GPIO port at
//! `0x0800_00C4` ([`crate::rtc`]).
//!
//! Every access moves the scheduler's clock forward by its true cost
//! ([`crate::waitstates`]). `peek*` reads without costing time, for the
//! debugger and tests.
//!
//! Special write rules:
//! - A byte written to palette RAM, or to the background part of VRAM, is
//!   written to both bytes of its halfword (those buses only take halfwords).
//! - A byte written to OAM, or to the sprite part of VRAM, is ignored.
//!
//! Open bus: nothing answers a read from an unmapped address, so the bus still
//! holds the last instruction the CPU fetched, and that is what the read
//! returns. (In Thumb state the fetched halfword shows on both halves; the
//! special mixes GBATEK lists for Thumb code in IWRAM, OAM and BIOS are not
//! modelled.) The BIOS protects itself the same way: read from outside the
//! BIOS, it returns the last instruction fetched from it.
//!
//! The bus also owns the timers ([`crate::timers`]), the DMA channels
//! ([`crate::dma`]; [`Bus::run_dma`] does the copying) and the sound
//! controller ([`crate::apu`]).
//!
//! The save chip's bus is 8 bits wide: a halfword or word read gets its byte
//! repeated, and a halfword or word write stores only the byte for that
//! address's position in the value.

#![allow(dead_code)] // Some accessors are first used by later milestones.

use crate::Event;
use crate::apu::{self, Apu};
use crate::cartridge::Cartridge;
use crate::dma::{self, Dma, Step};
use crate::link::{self, Cable};
use crate::ppu::{HBLANK_CYCLES, HDRAW_CYCLES, Ppu, VideoMemory};
use crate::prefetch::Prefetch;
use crate::save::SaveChip;
use crate::scheduler::{Cycle, Scheduler};
use crate::timers::Timers;
use crate::waitstates::{Access, WaitStates, Width};
use serde::{Deserialize, Serialize};

/// Interrupt sources: bits of `IE` and `IF`.
pub mod irq {
    pub const VBLANK: u16 = 1 << 0;
    pub const HBLANK: u16 = 1 << 1;
    pub const VCOUNT: u16 = 1 << 2;
    pub const TIMER0: u16 = 1 << 3;
    pub const SERIAL: u16 = 1 << 7;
    pub const DMA0: u16 = 1 << 8;
    pub const KEYPAD: u16 = 1 << 12;
    pub const GAMEPAK: u16 = 1 << 13;
    /// The 14 sources; bits 14–15 don't exist.
    pub const ALL: u16 = 0x3FFF;
}

const BIOS_SIZE: usize = 16 * 1024;

/// The BIOS's own IRQ handler, the first thing the CPU runs when it takes an
/// interrupt (vector `0x18`). Like the real BIOS it saves the registers the
/// game's handler may change, calls the handler whose address the game
/// stored at `0x03007FFC`, then returns to the interrupted code.
const IRQ_STUB: [u32; 6] = [
    0xE92D_500F, // stmfd sp!, {r0-r3, r12, lr}
    0xE3A0_0301, // mov   r0, #0x04000000
    0xE28F_E000, // add   lr, pc, #0          (return to the ldmfd below)
    0xE510_F004, // ldr   pc, [r0, #-4]       (0x03FFFFFC mirrors 0x03007FFC)
    0xE8BD_500F, // ldmfd sp!, {r0-r3, r12, lr}
    0xE25E_F004, // subs  pc, lr, #4          (back, restoring CPSR)
];
const IRQ_VECTOR: usize = 0x18;

/// What BIOS reads return before any BIOS code has run: the value the real
/// BIOS leaves after starting the game (GBATEK, "BIOS Read Protection").
const BIOS_LATCH_AT_START: u32 = 0xE129_F000;

/// A 16 KB BIOS area that holds only the IRQ stub. The BIOS functions games
/// call with SWI run in Rust instead (`cpu/bios.rs`).
fn built_in_bios() -> Box<[u8]> {
    let mut bios = zeroed(BIOS_SIZE);
    for (i, word) in IRQ_STUB.iter().enumerate() {
        let at = IRQ_VECTOR + i * 4;
        bios[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    bios
}

const EWRAM_SIZE: usize = 256 * 1024;
const IWRAM_SIZE: usize = 32 * 1024;
const IO_SIZE: usize = 0x400;
const PALETTE_SIZE: usize = 1024;
const VRAM_SIZE: usize = 96 * 1024;
const OAM_SIZE: usize = 1024;

/// I/O register offsets (from `0x0400_0000`).
const REG_DISPCNT: usize = 0x000;
const REG_DISPSTAT: usize = 0x004;
const REG_VCOUNT: usize = 0x006;
/// BG2's affine parameters (PA, PB, PC, PD) then reference point (X, Y);
/// BG3's follow 0x10 later.
const REG_BG2PA: usize = 0x020;
const REG_BG2X: usize = 0x028;
const REG_AFFINE_END: usize = 0x040;
/// DMA registers: 12 bytes per channel from here.
const REG_DMA: usize = 0x0B0;
const REG_DMA_END: usize = REG_DMA + 4 * 12;
/// Timer registers: 4 bytes per timer from here.
const REG_TIMERS: usize = 0x100;
const REG_TIMERS_END: usize = REG_TIMERS + 4 * 4;
/// The buttons: a bit per button, 0 = pressed (read-only).
const REG_KEYINPUT: usize = 0x130;
/// Keypad interrupt: bits 0–9 the buttons to watch, 14 IRQ on, 15 all of
/// them (1) or any of them (0).
const REG_KEYCNT: usize = 0x132;
const REG_IE: usize = 0x200;
const REG_IF: usize = 0x202;
const REG_WAITCNT: usize = 0x204;
const REG_IME: usize = 0x208;
const REG_HALTCNT: usize = 0x301;

/// Where VRAM's sprite area starts: after the backgrounds' 64 KB in tile
/// modes (0–2), after 80 KB in bitmap modes (3–5).
const VRAM_OBJ_START_TILE_MODES: usize = 0x1_0000;
const VRAM_OBJ_START_BITMAP_MODES: usize = 0x1_4000;

#[derive(Serialize, Deserialize)]
pub struct Bus {
    pub(crate) scheduler: Scheduler<Event>,
    cartridge: Cartridge,
    pub(crate) save: SaveChip,
    waits: WaitStates,
    /// Instructions the cartridge has read ahead.
    prefetch: Prefetch,
    ppu: Ppu,
    timers: Timers,
    pub(crate) dma: Dma,
    pub(crate) apu: Apu,
    #[serde(skip, default = "built_in_bios")]
    bios: Box<[u8]>,
    ewram: Box<[u8]>,
    iwram: Box<[u8]>,
    io: Box<[u8]>,
    palette: Box<[u8]>,
    vram: Box<[u8]>,
    oam: Box<[u8]>,

    /// The last instruction fetched: what unmapped reads return.
    open_bus: u32,
    /// The last instruction fetched from the BIOS: what BIOS reads return
    /// while the CPU runs code elsewhere.
    bios_latch: u32,
    /// Whether the CPU is fetching from the BIOS (then BIOS reads work).
    executing_bios: bool,
    /// The last value a DMA copied: what a DMA reading the BIOS (or nothing)
    /// gets instead.
    dma_latch: u32,

    /// Interrupts the game has enabled (`IE`).
    ie: u16,
    /// Interrupts requested by the hardware and not yet acknowledged (`IF`).
    if_: u16,
    /// The master switch (`IME`).
    ime: bool,
    /// Set by a write to `HALTCNT`; the CPU halts after this instruction.
    halt_requested: bool,
    /// The buttons held down, a bit each as in [`crate::buttons`].
    buttons: u16,

    /// This end of the link cable, while one is plugged in.
    #[serde(skip)]
    pub(crate) cable: Option<Cable>,
}

/// VRAM's odd mirror: the 128 KB window holds 96 KB, and its last 32 KB
/// repeat the 32 KB before it (`0x1_8000..` reads `0x1_0000..`).
fn vram_offset(addr: u32) -> usize {
    let offset = (addr & 0x1_FFFF) as usize;
    if offset >= 0x1_8000 {
        offset - 0x8000
    } else {
        offset
    }
}

/// `word` with byte `n` (0 = lowest) replaced: byte writes to wider registers.
fn with_byte(word: u32, n: usize, value: u8) -> u32 {
    let shift = n * 8;
    (word & !(0xFF << shift)) | u32::from(value) << shift
}

fn zeroed(len: usize) -> Box<[u8]> {
    vec![0; len].into_boxed_slice()
}

impl Bus {
    pub fn new(cartridge: Cartridge) -> Self {
        let mut scheduler = Scheduler::new();
        // The screen starts drawing line 0 at power-on.
        scheduler.schedule_at(HDRAW_CYCLES, Event::HBlank);
        scheduler.schedule_at(apu::SEQUENCER_CYCLES, Event::AudioSequencer);
        let save = SaveChip::new(cartridge.save_type());
        let mut bus = Self {
            scheduler,
            cartridge,
            save,
            waits: WaitStates::new(),
            prefetch: Prefetch::default(),
            ppu: Ppu::new(),
            timers: Timers::new(),
            dma: Dma::new(),
            apu: Apu::new(),
            bios: built_in_bios(),
            ewram: zeroed(EWRAM_SIZE),
            iwram: zeroed(IWRAM_SIZE),
            io: zeroed(IO_SIZE),
            palette: zeroed(PALETTE_SIZE),
            vram: zeroed(VRAM_SIZE),
            oam: zeroed(OAM_SIZE),
            open_bus: 0,
            bios_latch: BIOS_LATCH_AT_START,
            executing_bios: false,
            dma_latch: 0,
            ie: 0,
            if_: 0,
            ime: false,
            halt_requested: false,
            buttons: 0,
            cable: None,
        };
        bus.identity_affine();
        bus
    }

    /// Sets both affine backgrounds' matrices to "no rotation, no scaling"
    /// (PA = PD = 1.0), so a game that never writes them sees its bitmap
    /// modes unscaled. Power-on and RegisterRamReset do this.
    fn identity_affine(&mut self) {
        for bg in 0..2 {
            let params = REG_BG2PA + bg * 0x10;
            self.io[params..params + 8].copy_from_slice(&[0x00, 0x01, 0, 0, 0, 0, 0x00, 0x01]);
        }
    }

    // ── Instruction fetches (the CPU's pipeline uses these) ───────────────

    /// Fetches an ARM instruction. Like any read, but it also refreshes the
    /// open-bus value and the BIOS latch.
    pub fn fetch32(&mut self, addr: u32, access: Access) -> u32 {
        self.executing_bios = addr < BIOS_SIZE as u32;
        self.charge_fetch(addr, Width::Word, access);
        let op = self.peek32(addr);
        self.open_bus = op;
        if self.executing_bios {
            self.bios_latch = op;
        }
        op
    }

    /// Fetches a Thumb instruction; the bus shows it on both halves.
    pub fn fetch16(&mut self, addr: u32, access: Access) -> u16 {
        self.executing_bios = addr < BIOS_SIZE as u32;
        self.charge_fetch(addr, Width::Half, access);
        let op = self.peek16(addr);
        self.open_bus = u32::from(op) * 0x0001_0001;
        if self.executing_bios {
            self.bios_latch = self.open_bus;
        }
        op
    }

    // ── Interrupts and halt ───────────────────────────────────────────────

    /// The hardware asks for an interrupt: sets the bits in `IF`.
    pub fn request_interrupt(&mut self, bits: u16) {
        self.if_ |= bits & irq::ALL;
    }

    /// An enabled interrupt is waiting (`IE & IF`). This wakes a halted CPU
    /// even when `IME` is off.
    pub fn interrupt_waiting(&self) -> bool {
        self.ie & self.if_ != 0
    }

    /// The CPU's IRQ line: an enabled interrupt is waiting and `IME` is on.
    /// (The CPU still ignores it while the I bit in CPSR is set.)
    pub fn irq_line(&self) -> bool {
        self.ime && self.interrupt_waiting()
    }

    pub fn set_ime(&mut self, on: bool) {
        self.ime = on;
    }

    /// Whether the game asked to halt (since the last call).
    pub fn take_halt_request(&mut self) -> bool {
        std::mem::take(&mut self.halt_requested)
    }

    // ── Buttons ───────────────────────────────────────────────────────────

    /// Which buttons are held down (bits from [`crate::buttons`]).
    pub fn set_buttons(&mut self, pressed: u16) {
        self.buttons = pressed & crate::buttons::ALL;
        self.check_keypad_irq();
    }

    /// The keypad interrupt: requested while the buttons `KEYCNT` watches
    /// are held (any of them, or all of them).
    fn check_keypad_irq(&mut self) {
        let keycnt = u16::from_le_bytes([self.io[REG_KEYCNT], self.io[REG_KEYCNT + 1]]);
        if keycnt & (1 << 14) == 0 {
            return;
        }
        let watched = keycnt & crate::buttons::ALL;
        let held = self.buttons & watched;
        let all = keycnt & (1 << 15) != 0;
        if (all && held == watched) || (!all && held != 0) {
            self.request_interrupt(irq::KEYPAD);
        }
    }

    // ── Link cable ────────────────────────────────────────────────────────

    /// The game has the serial port in multi-player mode.
    pub fn multi_player(&self) -> bool {
        link::multi_player(self.io[link::REG_CNT + 1], self.io[link::REG_RCNT + 1])
    }

    /// The speed the game chose: 0 to 3.
    pub fn link_speed(&self) -> usize {
        usize::from(self.io[link::REG_CNT] & 3)
    }

    /// What the game sends next.
    pub fn link_send(&self) -> u16 {
        u16::from_le_bytes([self.io[link::REG_SEND], self.io[link::REG_SEND + 1]])
    }

    /// A transfer starts that is over at cycle `end`.
    pub fn begin_transfer(&mut self, end: Cycle) {
        self.io[link::REG_MULTI..link::REG_MULTI + 8].fill(0xFF);
        self.scheduler.schedule_at(end, Event::LinkDone);
    }

    /// The transfer is over: what everyone sent is here.
    pub fn link_done(&mut self) {
        // Nothing comes if the cable was pulled out.
        let Some(sent) = self.cable.as_mut().and_then(Cable::finish) else {
            return;
        };
        for (i, value) in sent.into_iter().enumerate() {
            let at = link::REG_MULTI + 2 * i;
            self.io[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
        if self.io[link::REG_CNT + 1] & link::IRQ_ON != 0 {
            self.request_interrupt(irq::SERIAL);
        }
    }

    #[cfg(test)]
    pub fn poke16(&mut self, addr: u32, value: u16) {
        self.store16(addr, value);
    }

    // ── Screen ────────────────────────────────────────────────────────────

    /// The screen's two alarms. Each books the other from its due cycle, so
    /// the timing doesn't drift when an alarm fires a few cycles late.
    pub fn video_event(&mut self, event: Event, due: Cycle) {
        let irqs = match event {
            Event::HBlank => {
                let mem = VideoMemory {
                    io: &self.io,
                    vram: &self.vram,
                    palette: &self.palette,
                    oam: &self.oam,
                };
                let irqs = self.ppu.hblank(mem);
                // HBlank DMAs run only on the visible lines.
                if usize::from(self.ppu.vcount()) < crate::ppu::HEIGHT {
                    self.dma.trigger(dma::Timing::HBlank);
                }
                self.scheduler
                    .schedule_at(due + HBLANK_CYCLES, Event::HDraw);
                irqs
            }
            Event::HDraw => {
                let irqs = self.ppu.next_line();
                if usize::from(self.ppu.vcount()) == crate::ppu::HEIGHT {
                    self.dma.trigger(dma::Timing::VBlank);
                }
                self.scheduler
                    .schedule_at(due + HDRAW_CYCLES, Event::HBlank);
                irqs
            }
            _ => unreachable!("not a video event: {event:?}"),
        };
        self.request_interrupt(irqs);
    }

    // ── Timers ────────────────────────────────────────────────────────────

    /// Timer `i`'s overflow alarm fired. Direct Sound plays its next
    /// samples on timers 0 and 1, and may ask DMA to refill its queues.
    pub fn timer_overflow(&mut self, i: usize, due: Cycle) {
        let (irqs, overflowed) = self.timers.overflow(i, due, &mut self.scheduler);
        self.request_interrupt(irqs);
        for timer in 0..2 {
            if overflowed & (1 << timer) != 0 {
                let refill = self.apu.timer_overflow(timer, due);
                if refill & 1 != 0 {
                    self.dma.request_fifo(apu::FIFO_A_ADDR);
                }
                if refill & 2 != 0 {
                    self.dma.request_fifo(apu::FIFO_B_ADDR);
                }
            }
        }
    }

    // ── Sound ─────────────────────────────────────────────────────────────

    /// The sound controller's alarms: an output sample, or a step of the
    /// 512 Hz frame sequencer.
    pub fn audio_event(&mut self, event: Event, due: Cycle) {
        match event {
            Event::AudioSample => self.apu.sample(due, &mut self.scheduler),
            Event::AudioSequencer => {
                self.apu.sequencer_step(due);
                self.scheduler
                    .schedule_at(due + apu::SEQUENCER_CYCLES, Event::AudioSequencer);
            }
            _ => unreachable!("not a sound event: {event:?}"),
        }
    }

    pub fn set_sample_rate(&mut self, rate: u32) {
        self.apu.set_sample_rate(rate, &mut self.scheduler);
    }

    // ── DMA ───────────────────────────────────────────────────────────────

    /// A DMA channel is waiting to run (the CPU must wait for it).
    pub fn dma_active(&self) -> bool {
        self.dma.next_pending().is_some()
    }

    /// Runs every waiting DMA channel to the end, lowest channel first.
    ///
    /// Cost (GBATEK, "DMA Transfer Timing"): 2 internal cycles (4 if both
    /// addresses are in the cartridge), then the first read and write are
    /// non-sequential and the rest sequential, each at its region's speed.
    pub fn run_dma(&mut self) {
        while let Some(i) = self.dma.next_pending() {
            let mut c = self.dma.channels[i];
            let fifo = self.dma.is_fifo(i);
            if fifo {
                c.count = 4;
            }
            let (size, width) = if c.words() || fifo {
                (4, Width::Word)
            } else {
                (2, Width::Half)
            };
            let in_cartridge = |addr: u32| (0x0800_0000..0x0E00_0000).contains(&addr);
            // Reading the cartridge ROM always moves forward, whatever the
            // source step says (GBATEK, "DMA Transfers").
            let source_step = if in_cartridge(c.source) {
                Step::Increment
            } else {
                c.source_step()
            };
            let dest_step = if fifo { Step::Fixed } else { c.dest_step() };
            let (source_delta, dest_delta) = (source_step.delta(size), dest_step.delta(size));
            let mut source = c.source & !(size - 1);
            let mut dest = c.dest & !(size - 1);

            self.idle(if in_cartridge(source) && in_cartridge(dest) {
                4
            } else {
                2
            });
            if self.eeprom_at(dest)
                && let Some(chip) = self.save.eeprom_mut()
            {
                chip.hint(c.count);
            }
            let mut access = Access::NonSeq;
            for _ in 0..c.count {
                if source >= 0x0200_0000 {
                    self.dma_latch = match width {
                        Width::Word => self.read32(source, access),
                        _ => u32::from(self.read16(source, access)) * 0x0001_0001,
                    };
                } else {
                    // The BIOS can't be read by DMA (and below it is nothing):
                    // the bus still holds the last value copied.
                    self.charge(source, width, access);
                }
                match width {
                    Width::Word => self.write32(dest, self.dma_latch, access),
                    _ => self.write16(dest, (self.dma_latch >> ((dest & 2) * 8)) as u16, access),
                }
                source = source.wrapping_add(source_delta);
                dest = dest.wrapping_add(dest_delta);
                access = Access::Seq;
            }

            let channel = &mut self.dma.channels[i];
            channel.source = source;
            channel.dest = dest;
            if self.dma.finished(i) {
                self.request_interrupt(irq::DMA0 << i);
            }
        }
    }

    /// The picture: 240×160 RGBA.
    pub fn frame(&self) -> &[u8] {
        self.ppu.frame()
    }

    /// Whether VBlank started (since the last call): a frame is complete.
    pub fn take_frame_ready(&mut self) -> bool {
        self.ppu.take_frame_ready()
    }

    /// See [`Scheduler::rewind_to`].
    pub fn rewind_to(&mut self, at: Cycle) {
        self.scheduler.rewind_to(at);
    }

    /// Lets time pass until cycle `at` (halt: nothing runs until an alarm).
    pub fn idle_until(&mut self, at: Cycle) {
        let now = self.now();
        if at > now {
            self.prefetch.run((at - now) as u32, &self.waits);
            self.scheduler.advance_by(at - now);
        }
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.cartridge
    }

    pub fn cartridge_mut(&mut self) -> &mut Cartridge {
        &mut self.cartridge
    }

    /// The current cycle.
    pub fn now(&self) -> Cycle {
        self.scheduler.now()
    }

    /// The CPU's internal cycles (multiplies, shifts by register, ...): time
    /// passes without a memory access.
    pub fn idle(&mut self, cycles: u32) {
        self.prefetch.run(cycles, &self.waits);
        self.scheduler.advance(cycles);
    }

    // ── Timed access (the CPU and DMA use these) ──────────────────────────

    pub fn read8(&mut self, addr: u32, access: Access) -> u8 {
        self.charge(addr, Width::Byte, access);
        self.peek8(addr)
    }

    pub fn read16(&mut self, addr: u32, access: Access) -> u16 {
        self.charge(addr, Width::Half, access);
        if self.eeprom_at(addr)
            && let Some(chip) = self.save.eeprom_mut()
        {
            return chip.read();
        }
        self.peek16(addr)
    }

    /// Whether `addr` reaches the EEPROM: anywhere in `0x0D` for games up
    /// to 16 MB, else its top 256 bytes.
    fn eeprom_at(&self, addr: u32) -> bool {
        addr >> 24 == 0x0D
            && self.save.eeprom().is_some()
            && (self.cartridge.rom_len() <= 0x0100_0000 || addr & 0x00FF_FFFF >= 0x00FF_FF00)
    }

    pub fn read32(&mut self, addr: u32, access: Access) -> u32 {
        self.charge(addr, Width::Word, access);
        self.peek32(addr)
    }

    pub fn write8(&mut self, addr: u32, value: u8, access: Access) {
        self.charge(addr, Width::Byte, access);
        self.store8(addr, value);
    }

    pub fn write16(&mut self, addr: u32, value: u16, access: Access) {
        self.charge(addr, Width::Half, access);
        self.store16(addr, value);
    }

    pub fn write32(&mut self, addr: u32, value: u32, access: Access) {
        self.charge(addr, Width::Word, access);
        self.store32(addr, value);
    }

    /// The time a data access takes. One to the cartridge (ROM or save chip)
    /// stops its read-ahead.
    fn charge(&mut self, addr: u32, width: Width, access: Access) {
        if (0x08..=0x0F).contains(&(addr >> 24)) && self.prefetch.stop(&self.waits) {
            self.idle(1);
        }
        self.idle(self.waits.cycles(addr, width, access));
    }

    /// The time fetching an instruction takes: less if the cartridge's
    /// read-ahead has it already.
    fn charge_fetch(&mut self, addr: u32, width: Width, access: Access) {
        if !(0x08..=0x0D).contains(&(addr >> 24)) {
            self.idle(self.waits.cycles(addr, width, access));
        } else if let Some(cycles) = self.prefetch.take(addr, width, &self.waits) {
            self.idle(cycles);
        } else {
            self.prefetch.stop(&self.waits);
            self.idle(self.waits.cycles(addr, width, access));
            if self.waits.prefetch() {
                self.prefetch.start(addr, width, &self.waits);
            }
        }
    }

    // ── Untimed reads (debugger, tests) ───────────────────────────────────

    pub fn peek8(&self, addr: u32) -> u8 {
        if let Some((mem, offset)) = self.ram(addr) {
            return mem[offset];
        }
        match addr >> 24 {
            0x00 if (addr as usize) < BIOS_SIZE => {
                if self.executing_bios {
                    self.bios[addr as usize]
                } else {
                    (self.bios_latch >> ((addr & 3) * 8)) as u8
                }
            }
            0x04 => self.io_read8(addr),
            0x08..=0x0D => self.cartridge.read8(addr),
            0x0E | 0x0F => self.save.read(addr),
            _ => self.unmapped_read(addr),
        }
    }

    /// Reads a halfword; the address is forced to a multiple of 2.
    pub fn peek16(&self, addr: u32) -> u16 {
        let addr = addr & !1;
        if let Some((mem, offset)) = self.ram(addr) {
            return u16::from_le_bytes([mem[offset], mem[offset + 1]]);
        }
        match addr >> 24 {
            0x0D if self.eeprom_at(addr) => self.save.eeprom().map_or(1, |chip| chip.peek()),
            0x08..=0x0D => self.cartridge.read16(addr),
            // 8-bit save chip: the byte shows on both halves of the bus.
            0x0E | 0x0F => u16::from(self.peek8(addr)) * 0x0101,
            _ => u16::from_le_bytes([self.peek8(addr), self.peek8(addr + 1)]),
        }
    }

    /// Reads a word; the address is forced to a multiple of 4. (Rotating a
    /// misaligned `LDR` result is the CPU's job.)
    pub fn peek32(&self, addr: u32) -> u32 {
        let addr = addr & !3;
        if let Some((mem, offset)) = self.ram(addr) {
            return u32::from_le_bytes([
                mem[offset],
                mem[offset + 1],
                mem[offset + 2],
                mem[offset + 3],
            ]);
        }
        match addr >> 24 {
            0x0E | 0x0F => u32::from(self.peek8(addr)) * 0x0101_0101,
            _ => u32::from(self.peek16(addr)) | u32::from(self.peek16(addr + 2)) << 16,
        }
    }

    // ── Stores (no timing; the timed writes above call these) ─────────────

    fn store8(&mut self, addr: u32, value: u8) {
        match addr >> 24 {
            0x02 | 0x03 => {
                let (mem, offset) = self.ram_mut(addr).expect("work RAM is mapped");
                mem[offset] = value;
            }
            0x04 => self.io_write8(addr, value),
            // Palette and background VRAM only take halfwords: the byte lands
            // in both halves.
            0x05 => self.store16(addr & !1, u16::from(value) * 0x0101),
            0x06 => {
                if vram_offset(addr) < self.vram_obj_start() {
                    self.store16(addr & !1, u16::from(value) * 0x0101);
                }
            }
            0x07 => {}               // OAM ignores bytes
            0x00 | 0x08..=0x0D => {} // BIOS and ROM are read-only
            0x0E | 0x0F => self.save.write(addr, value),
            _ => self.unmapped_write(addr),
        }
    }

    fn store16(&mut self, addr: u32, value: u16) {
        if matches!(addr >> 24, 0x0E | 0x0F) {
            return self.store8(addr, (value >> ((addr & 1) * 8)) as u8);
        }
        let addr = addr & !1;
        if let Some((mem, offset)) = self.ram_mut(addr) {
            mem[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            return;
        }
        match addr >> 24 {
            0x04 => {
                let [lo, hi] = value.to_le_bytes();
                self.io_write8(addr, lo);
                self.io_write8(addr + 1, hi);
            }
            0x0D if self.eeprom_at(addr) => {
                if let Some(chip) = self.save.eeprom_mut() {
                    chip.write(value);
                }
            }
            0x08..=0x0D => self.cartridge.write16(addr, value),
            0x00 => {} // read-only
            _ => self.unmapped_write(addr),
        }
    }

    fn store32(&mut self, addr: u32, value: u32) {
        if matches!(addr >> 24, 0x0E | 0x0F) {
            return self.store8(addr, (value >> ((addr & 3) * 8)) as u8);
        }
        let addr = addr & !3;
        if let Some((mem, offset)) = self.ram_mut(addr) {
            mem[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            return;
        }
        match addr >> 24 {
            0x04 => {
                for (i, byte) in value.to_le_bytes().into_iter().enumerate() {
                    self.io_write8(addr + i as u32, byte);
                }
            }
            0x00 | 0x08..=0x0D => {} // read-only
            _ => self.unmapped_write(addr),
        }
    }

    // ── Plain memory ──────────────────────────────────────────────────────

    /// The backing memory and offset for regions that are plain RAM, with
    /// their mirrors applied.
    fn ram(&self, addr: u32) -> Option<(&[u8], usize)> {
        let a = addr as usize;
        Some(match addr >> 24 {
            0x02 => (&self.ewram, a & (EWRAM_SIZE - 1)),
            0x03 => (&self.iwram, a & (IWRAM_SIZE - 1)),
            0x05 => (&self.palette, a & (PALETTE_SIZE - 1)),
            0x06 => (&self.vram, vram_offset(addr)),
            0x07 => (&self.oam, a & (OAM_SIZE - 1)),
            _ => return None,
        })
    }

    fn ram_mut(&mut self, addr: u32) -> Option<(&mut [u8], usize)> {
        let a = addr as usize;
        Some(match addr >> 24 {
            0x02 => (&mut self.ewram, a & (EWRAM_SIZE - 1)),
            0x03 => (&mut self.iwram, a & (IWRAM_SIZE - 1)),
            0x05 => (&mut self.palette, a & (PALETTE_SIZE - 1)),
            0x06 => (&mut self.vram, vram_offset(addr)),
            0x07 => (&mut self.oam, a & (OAM_SIZE - 1)),
            _ => return None,
        })
    }

    fn vram_obj_start(&self) -> usize {
        let mode = self.io[REG_DISPCNT] & 7;
        if mode >= 3 {
            VRAM_OBJ_START_BITMAP_MODES
        } else {
            VRAM_OBJ_START_TILE_MODES
        }
    }

    // ── I/O registers ─────────────────────────────────────────────────────
    // Registers without a part of their own yet are stored as plain bytes;
    // each part takes over its registers as it arrives.

    fn io_read8(&self, addr: u32) -> u8 {
        let offset = (addr & 0x00FF_FFFF) as usize;
        let [ie_lo, ie_hi] = self.ie.to_le_bytes();
        let [if_lo, if_hi] = self.if_.to_le_bytes();
        let [stat_lo, stat_hi] = self.ppu.dispstat().to_le_bytes();
        match offset {
            REG_DISPSTAT => stat_lo,
            o if o == REG_DISPSTAT + 1 => stat_hi,
            REG_VCOUNT => self.ppu.vcount() as u8,
            o if o == REG_VCOUNT + 1 => 0,
            REG_IE => ie_lo,
            o if o == REG_IE + 1 => ie_hi,
            REG_IF => if_lo,
            o if o == REG_IF + 1 => if_hi,
            REG_IME => u8::from(self.ime),
            0x209..=0x20B => 0,
            // 0 = pressed, so the register is the held buttons inverted.
            REG_KEYINPUT => !self.buttons as u8,
            o if o == REG_KEYINPUT + 1 => ((!self.buttons & crate::buttons::ALL) >> 8) as u8,
            apu::FIRST_REG..apu::END_REG => self.apu.read8(offset),
            REG_DMA..REG_DMA_END => self.dma_read8(offset - REG_DMA),
            REG_TIMERS..REG_TIMERS_END => self.timer_read8(offset - REG_TIMERS),
            link::REG_CNT if self.multi_player() => match &self.cable {
                Some(cable) => cable.control(self.io[offset]),
                None => self.io[offset],
            },
            _ => match self.io.get(offset) {
                Some(&b) => b,
                None => self.unmapped_read(addr),
            },
        }
    }

    fn io_write8(&mut self, addr: u32, value: u8) {
        let offset = (addr & 0x00FF_FFFF) as usize;
        if offset >= IO_SIZE {
            return self.unmapped_write(addr);
        }
        let value16 = u16::from(value);
        let dispstat = self.ppu.dispstat();
        match offset {
            REG_DISPSTAT => self.ppu.write_dispstat((dispstat & 0xFF00) | value16),
            o if o == REG_DISPSTAT + 1 => {
                self.ppu.write_dispstat((dispstat & 0x00FF) | value16 << 8)
            }
            REG_VCOUNT | 0x007 => {} // read-only
            REG_IE => self.ie = (self.ie & 0xFF00) | value16,
            o if o == REG_IE + 1 => self.ie = ((self.ie & 0x00FF) | value16 << 8) & irq::ALL,
            // Writing 1 to an IF bit acknowledges (clears) that interrupt.
            REG_IF => self.if_ &= !value16,
            o if o == REG_IF + 1 => self.if_ &= !(value16 << 8),
            REG_IME => self.ime = value & 1 != 0,
            0x209..=0x20B => {}
            REG_KEYINPUT | 0x131 => {} // read-only
            REG_KEYCNT | 0x133 => {
                self.io[offset] = value;
                self.check_keypad_irq();
            }
            apu::FIRST_REG..apu::END_REG => {
                let now = self.now();
                self.apu.write8(offset, value, now);
            }
            REG_DMA..REG_DMA_END => self.dma_write8(offset - REG_DMA, value),
            REG_TIMERS..REG_TIMERS_END => self.timer_write8(offset - REG_TIMERS, value),
            link::REG_CNT => {
                self.io[offset] = value;
                if value & link::START != 0
                    && let Some(cable) = &mut self.cable
                {
                    cable.ask_start();
                }
            }
            REG_WAITCNT => {
                self.io[offset] = value;
                self.refresh_waitcnt();
            }
            o if o == REG_WAITCNT + 1 => {
                self.io[offset] = value & 0x7F; // bit 15 (cartridge type) is read-only
                self.refresh_waitcnt();
            }
            // The affine reference points: the PPU starts from them anew.
            REG_BG2X..REG_AFFINE_END if (offset - REG_BG2X) % 0x10 < 8 => {
                self.io[offset] = value;
                let start = offset & !3;
                let which = (start - REG_BG2X) / 0x10 * 2 + (start - REG_BG2X) % 0x10 / 4;
                let word = u32::from_le_bytes(self.io[start..start + 4].try_into().unwrap());
                self.ppu.write_reference(which, word);
            }
            REG_HALTCNT => {
                if value & 0x80 != 0 {
                    // Stop mode switches off even the screen and sound until a
                    // keypad, cartridge or serial interrupt. Halt is close enough.
                    warn_once!("STOP mode requested; treated as halt");
                }
                self.halt_requested = true;
            }
            _ => self.io[offset] = value,
        }
    }

    /// A byte of the DMA registers (`at` counts from `DMA0SAD`). Only the
    /// control registers can be read; the rest read as 0.
    fn dma_read8(&self, at: usize) -> u8 {
        let c = &self.dma.channels[at / 12];
        match at % 12 {
            10 => c.control as u8,
            11 => (c.control >> 8) as u8,
            _ => 0,
        }
    }

    fn dma_write8(&mut self, at: usize, value: u8) {
        let i = at / 12;
        let c = &mut self.dma.channels[i];
        let byte = at % 12;
        match byte {
            0..4 => c.source_reg = with_byte(c.source_reg, byte, value),
            4..8 => c.dest_reg = with_byte(c.dest_reg, byte - 4, value),
            8..10 => c.count_reg = with_byte(c.count_reg.into(), byte - 8, value) as u16,
            _ => {
                let control = with_byte(c.control.into(), byte - 10, value) as u16;
                self.dma.write_control(i, control);
            }
        }
    }

    /// A byte of the timer registers (`at` counts from `TM0CNT_L`).
    fn timer_read8(&self, at: usize) -> u8 {
        let i = at / 4;
        match at % 4 {
            0 => self.timers.counter(i, self.now()) as u8,
            1 => (self.timers.counter(i, self.now()) >> 8) as u8,
            2 => self.timers.control(i) as u8,
            _ => 0,
        }
    }

    fn timer_write8(&mut self, at: usize, value: u8) {
        let i = at / 4;
        match at % 4 {
            byte @ (0 | 1) => {
                let reload = with_byte(u32::from(self.timers.reload(i)), byte, value) as u16;
                self.timers.write_reload(i, reload);
            }
            // The control register's top byte has no bits.
            2 => self
                .timers
                .write_control(i, value.into(), &mut self.scheduler),
            _ => {}
        }
    }

    /// The BIOS function RegisterRamReset: clears the memory and registers
    /// `flags` selects (GBATEK, "SWI 01h").
    pub fn register_ram_reset(&mut self, flags: u32) {
        if flags & 0x01 != 0 {
            self.ewram.fill(0);
        }
        if flags & 0x02 != 0 {
            // The top 512 bytes hold the stacks and the IRQ handler address.
            self.iwram[..IWRAM_SIZE - 0x200].fill(0);
        }
        if flags & 0x04 != 0 {
            self.palette.fill(0);
        }
        if flags & 0x08 != 0 {
            self.vram.fill(0);
        }
        if flags & 0x10 != 0 {
            self.oam.fill(0);
        }
        let mut fill_io = |range: std::ops::Range<u32>, value: u8| {
            for offset in range {
                self.io_write8(0x0400_0000 + offset, value);
            }
        };
        if flags & 0x20 != 0 {
            fill_io(0x120..0x160, 0); // serial
        }
        if flags & 0x40 != 0 {
            // Sound, but not SOUNDBIAS: that goes back to 0x200, the level
            // silence sits at. Left at 0, everything below silence would be
            // clipped off and the music would sound broken.
            fill_io(0x060..0x088, 0);
            fill_io(0x08A..0x0B0, 0);
            fill_io(0x088..0x089, 0x00);
            fill_io(0x089..0x08A, 0x02);
        }
        if flags & 0x80 != 0 {
            fill_io(0x000..0x060, 0); // display
            fill_io(0x0B0..0x120, 0); // DMA, timers
            self.identity_affine();
        }
        // The BIOS always leaves the display in forced blank.
        self.store16(0x0400_0000, 0x0080);
    }

    fn refresh_waitcnt(&mut self) {
        let waitcnt = u16::from_le_bytes([self.io[REG_WAITCNT], self.io[REG_WAITCNT + 1]]);
        self.waits.set_waitcnt(waitcnt);
        self.prefetch.stop(&self.waits);
    }

    // ── Nothing there ─────────────────────────────────────────────────────

    /// Open bus: the last fetched instruction shows through.
    fn unmapped_read(&self, addr: u32) -> u8 {
        warn_once!("read from unmapped address {addr:#010X} (returns open bus)");
        (self.open_bus >> ((addr & 3) * 8)) as u8
    }

    fn unmapped_write(&self, addr: u32) {
        warn_once!("write to unmapped address {addr:#010X} ignored");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::test_rom;
    use Access::{NonSeq, Seq};

    fn bus() -> Bus {
        Bus::new(Cartridge::new(test_rom(0x400)).unwrap())
    }

    #[test]
    fn work_ram_mirrors() {
        let mut b = bus();
        b.write32(0x0200_0010, 0xDEAD_BEEF, NonSeq);
        assert_eq!(b.peek32(0x0204_0010), 0xDEAD_BEEF); // EWRAM every 256 KB
        assert_eq!(b.peek32(0x02FC_0010), 0xDEAD_BEEF);
        b.write16(0x0300_0020, 0x1234, NonSeq);
        assert_eq!(b.peek16(0x0300_8020), 0x1234); // IWRAM every 32 KB
        assert_eq!(b.peek16(0x03FF_8020), 0x1234);
    }

    #[test]
    fn iwram_top_is_where_the_stacks_live() {
        // Games address the top of IWRAM as 0x03FFFFxx; it must be the same
        // memory as 0x03007Fxx (the BIOS stack area, v1-notes).
        let mut b = bus();
        b.write32(0x03FF_FFFC, 0x0800_0123, NonSeq);
        assert_eq!(b.peek32(0x0300_7FFC), 0x0800_0123);
    }

    #[test]
    fn palette_and_oam_mirror_every_kilobyte() {
        let mut b = bus();
        b.write16(0x0500_0002, 0x7FFF, NonSeq);
        assert_eq!(b.peek16(0x0500_0402), 0x7FFF);
        b.write32(0x0700_0008, 0x1122_3344, NonSeq);
        assert_eq!(b.peek32(0x0700_0408), 0x1122_3344);
    }

    #[test]
    fn vram_upper_32kb_repeats_the_32kb_before() {
        let mut b = bus();
        b.write16(0x0601_0000, 0xABCD, NonSeq);
        assert_eq!(b.peek16(0x0601_8000), 0xABCD);
        // And the whole 128 KB window repeats.
        assert_eq!(b.peek16(0x0603_0000), 0xABCD);
        b.write16(0x0601_FFFE, 0x5555, NonSeq);
        assert_eq!(b.peek16(0x0601_7FFE), 0x5555);
    }

    #[test]
    fn byte_writes_to_palette_fill_the_halfword() {
        let mut b = bus();
        b.write8(0x0500_0001, 0x42, NonSeq);
        assert_eq!(b.peek16(0x0500_0000), 0x4242);
    }

    #[test]
    fn byte_writes_to_oam_are_ignored() {
        let mut b = bus();
        b.write8(0x0700_0000, 0x42, NonSeq);
        assert_eq!(b.peek16(0x0700_0000), 0);
    }

    #[test]
    fn byte_writes_to_vram_depend_on_the_area() {
        let mut b = bus();
        // Tile modes: background area (first 64 KB) fills the halfword...
        b.write8(0x0600_1000, 0x42, NonSeq);
        assert_eq!(b.peek16(0x0600_1000), 0x4242);
        // ...the sprite area ignores bytes.
        b.write8(0x0601_0000, 0x42, NonSeq);
        assert_eq!(b.peek16(0x0601_0000), 0);
        // Bitmap modes (mode 3): the background area grows to 80 KB.
        b.write16(0x0400_0000, 3, NonSeq);
        b.write8(0x0601_0000, 0x42, NonSeq);
        assert_eq!(b.peek16(0x0601_0000), 0x4242);
        b.write8(0x0601_4000, 0x42, NonSeq);
        assert_eq!(b.peek16(0x0601_4000), 0);
    }

    #[test]
    fn rom_is_read_only() {
        let mut b = bus();
        let before = b.peek32(0x0800_0000);
        b.write32(0x0800_0000, 0xFFFF_FFFF, NonSeq);
        b.write8(0x0800_0000, 0xFF, NonSeq);
        assert_eq!(b.peek32(0x0800_0000), before);
    }

    #[test]
    fn rom_words_are_two_halfwords() {
        let b = bus();
        // The header's fixed byte 0x96 at 0xB2, read as part of a word.
        assert_eq!(b.peek32(0x0800_00B0) >> 16 & 0xFF, 0x96);
    }

    #[test]
    fn misaligned_access_is_forced_aligned() {
        let mut b = bus();
        b.write32(0x0300_0003, 0x1122_3344, NonSeq);
        assert_eq!(b.peek32(0x0300_0000), 0x1122_3344);
        assert_eq!(b.peek16(0x0300_0003), 0x1122);
    }

    #[test]
    fn unmapped_reads_return_zero_and_do_not_panic() {
        let mut b = bus();
        assert_eq!(b.read32(0x1000_0000, NonSeq), 0);
        b.write32(0xFFFF_FFF0, 1, NonSeq);
        assert_eq!(b.peek8(0x0400_0800), 0); // past the I/O block
    }

    #[test]
    fn every_access_moves_the_clock_by_its_cost() {
        let mut b = bus();
        b.read32(0x0300_0000, NonSeq); // IWRAM: 1
        assert_eq!(b.now(), 1);
        b.read32(0x0200_0000, NonSeq); // EWRAM word: 6
        assert_eq!(b.now(), 7);
        b.read16(0x0800_0100, NonSeq); // ROM at power-on: 5
        b.read16(0x0800_0102, Seq); // then 3
        assert_eq!(b.now(), 15);
        b.idle(2);
        assert_eq!(b.now(), 17);
    }

    #[test]
    fn writing_waitcnt_changes_cartridge_speed() {
        let mut b = bus();
        b.write16(0x0400_0204, 0x4317, NonSeq);
        let before = b.now();
        b.read16(0x0800_0100, NonSeq);
        assert_eq!(b.now() - before, 4); // was 5
        // Bit 15 is read-only.
        b.write16(0x0400_0204, 0xFFFF, NonSeq);
        assert_eq!(b.peek16(0x0400_0204), 0x7FFF);
    }
}
