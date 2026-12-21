//! The ARM7TDMI: the GBA's CPU.
//!
//! Two instruction sets: ARM (32-bit, `arm.rs`) and Thumb (16-bit, `thumb.rs`).
//! The T bit in CPSR says which one is running.
//!
//! ## The pipeline
//! The real CPU works on three instructions at once: one executing, one being
//! decoded, one being fetched. So while an instruction executes, PC (`r15`)
//! already points two instructions ahead: its own address + 8 (ARM) or + 4
//! (Thumb). This model keeps the two fetched instructions in `pipeline`:
//!
//! 1. take `pipeline[0]` to execute, move `pipeline[1]` up;
//! 2. fetch the instruction at `r15` into `pipeline[1]`: a **sequential**
//!    access, unless the instruction before touched memory elsewhere;
//! 3. execute (with `r15` = own address + 8 / + 4);
//! 4. move `r15` on by one instruction, unless the instruction branched.
//!
//! A branch **flushes** the pipeline: a non-sequential fetch at the target and
//! a sequential one after it. The official timings (GBATEK, "ARM CPU
//! Instruction Cycle Times") come out of this on their own, e.g. a branch is
//! 2S + 1N: the fetch of step 2, then the two refill fetches.

mod alu;
mod arm;
mod bios;
pub mod disasm;
#[cfg(test)]
mod tests;
mod thumb;

use crate::bus::Bus;
use crate::scheduler::Cycle;
use crate::waitstates::Access;
use serde::{Deserialize, Serialize};

pub const FLAG_N: u32 = 1 << 31;
pub const FLAG_Z: u32 = 1 << 30;
pub const FLAG_C: u32 = 1 << 29;
pub const FLAG_V: u32 = 1 << 28;
pub const FLAG_IRQ_DISABLE: u32 = 1 << 7;
pub const FLAG_T: u32 = 1 << 5;
const MODE_MASK: u32 = 0x1F;

/// The processor modes. Each exception has its own, with its own copies of
/// some registers ("banked" registers).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    User = 0x10,
    Fiq = 0x11,
    Irq = 0x12,
    Supervisor = 0x13,
    Abort = 0x17,
    Undefined = 0x1B,
    System = 0x1F,
}

impl Mode {
    fn from_bits(bits: u32) -> Option<Self> {
        Some(match bits & MODE_MASK {
            0x10 => Self::User,
            0x11 => Self::Fiq,
            0x12 => Self::Irq,
            0x13 => Self::Supervisor,
            0x17 => Self::Abort,
            0x1B => Self::Undefined,
            0x1F => Self::System,
            _ => return None,
        })
    }

    /// Which set of banked registers (r13, r14, SPSR) the mode uses. User and
    /// System share bank 0, which has no SPSR.
    fn bank(self) -> usize {
        match self {
            Self::User | Self::System => 0,
            Self::Fiq => 1,
            Self::Irq => 2,
            Self::Supervisor => 3,
            Self::Abort => 4,
            Self::Undefined => 5,
        }
    }
}

/// A snapshot of the registers, for the debugger, the CLI and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuState {
    /// r0–r15 as the current mode sees them. `regs[15]` is the address of the
    /// next instruction to execute (not the pipeline's PC + 8).
    pub regs: [u32; 16],
    pub cpsr: u32,
}

#[derive(Serialize, Deserialize)]
pub struct Cpu {
    /// The registers visible in the current mode. `regs[15]` runs ahead of
    /// the executing instruction (see the module comment).
    regs: [u32; 16],
    cpsr: u32,
    /// Saved PSR per bank; index 0 (User/System) is unused.
    spsr: [u32; 6],
    /// r13 and r14 of each bank, while that bank isn't active.
    banked_sp_lr: [[u32; 2]; 6],
    /// r8–r12 of FIQ mode and of every other mode, while not active.
    fiq_r8_r12: [u32; 5],
    other_r8_r12: [u32; 5],
    /// The two fetched instructions: `[0]` executes next.
    pipeline: [u32; 2],
    /// How the next fetch reaches memory: sequential, unless the last
    /// instruction accessed data elsewhere.
    fetch_access: Access,
    /// Set when the executing instruction refilled the pipeline.
    flushed: bool,
    /// Asleep until an enabled interrupt is requested (`HALTCNT`, or the
    /// BIOS functions Halt and IntrWait).
    pub(crate) halted: bool,
    /// A BIOS IntrWait in progress.
    intr_wait: Option<IntrWait>,
    /// A long BIOS function has done its work and still takes time until this
    /// cycle; an interrupt may come in meanwhile (see `bios.rs`). Not kept in
    /// a save state: one loaded just goes on.
    #[serde(skip)]
    pub(crate) bios_until: Option<Cycle>,
}

/// IntrWait waits for the game's own interrupt handler to mark an interrupt
/// as handled in the BIOS flags at `0x03007FF8`, not for `IF` itself.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct IntrWait {
    /// The interrupt bits being waited for.
    mask: u16,
    /// The instruction after the SWI: where the game carries on afterwards.
    resume: u32,
}

impl Cpu {
    /// Starts the CPU in the state the BIOS leaves behind when it hands over
    /// to the cartridge (v1-notes, "Running without the BIOS works"):
    /// System mode, the three stacks set up, PC at the start of the ROM.
    pub fn new_skip_bios(bus: &mut Bus) -> Self {
        let mut cpu = Self {
            regs: [0; 16],
            cpsr: Mode::System as u32,
            spsr: [0; 6],
            banked_sp_lr: [[0; 2]; 6],
            fiq_r8_r12: [0; 5],
            other_r8_r12: [0; 5],
            pipeline: [0; 2],
            fetch_access: Access::NonSeq,
            flushed: false,
            halted: false,
            intr_wait: None,
            bios_until: None,
        };
        cpu.regs[13] = 0x0300_7F00;
        cpu.banked_sp_lr[Mode::Irq.bank()][0] = 0x0300_7FA0;
        cpu.banked_sp_lr[Mode::Supervisor.bank()][0] = 0x0300_7FE0;
        cpu.jump(bus, 0x0800_0000);
        cpu
    }

    pub fn state(&self) -> CpuState {
        let mut regs = self.regs;
        regs[15] = regs[15].wrapping_sub(if self.thumb() { 4 } else { 8 });
        CpuState {
            regs,
            cpsr: self.cpsr,
        }
    }

    pub fn thumb(&self) -> bool {
        self.cpsr & FLAG_T != 0
    }

    pub fn mode(&self) -> Mode {
        Mode::from_bits(self.cpsr).unwrap_or(Mode::System)
    }

    /// The address of the next instruction to execute.
    fn next_address(&self) -> u32 {
        self.regs[15].wrapping_sub(if self.thumb() { 4 } else { 8 })
    }

    /// Whether IRQs are masked (the I bit in CPSR).
    pub fn irq_disabled(&self) -> bool {
        self.flag(FLAG_IRQ_DISABLE)
    }

    /// Takes an IRQ: called between instructions when the IRQ line is up and
    /// IRQs aren't masked. Jumps to the BIOS's IRQ vector in IRQ mode; the
    /// handler returns with `subs pc, lr, #4`, so LR is the next instruction
    /// + 4.
    pub fn interrupt(&mut self, bus: &mut Bus) {
        self.halted = false;
        let return_addr = self.next_address().wrapping_add(4);
        let old_cpsr = self.cpsr;
        self.set_mode(Mode::Irq);
        self.spsr[Mode::Irq.bank()] = old_cpsr;
        self.regs[14] = return_addr;
        self.cpsr = (self.cpsr & !FLAG_T) | FLAG_IRQ_DISABLE;
        self.jump(bus, 0x18);
    }

    /// Executes one instruction. Its cost lands on the bus's clock.
    pub fn step(&mut self, bus: &mut Bus) {
        // Back at the instruction after an IntrWait: done if the game's
        // handler flagged the interrupt, otherwise wait again.
        if let Some(wait) = self.intr_wait
            && self.next_address() == wait.resume
        {
            if bios::take_intr_flags(bus, wait.mask) {
                self.intr_wait = None;
            } else {
                self.halted = true;
                bus.idle(1); // always make progress, even if woken at once
                return;
            }
        }

        self.flushed = false;
        if self.thumb() {
            let op = self.pipeline[0] as u16;
            self.pipeline[0] = self.pipeline[1];
            self.pipeline[1] = u32::from(bus.fetch16(self.regs[15], self.fetch_access));
            self.fetch_access = Access::Seq;
            self.execute_thumb(bus, op);
            if !self.flushed {
                self.regs[15] = self.regs[15].wrapping_add(2);
            }
        } else {
            let op = self.pipeline[0];
            self.pipeline[0] = self.pipeline[1];
            self.pipeline[1] = bus.fetch32(self.regs[15], self.fetch_access);
            self.fetch_access = Access::Seq;
            if self.condition_passed(op >> 28) {
                self.execute_arm(bus, op);
            }
            if !self.flushed {
                self.regs[15] = self.regs[15].wrapping_add(4);
            }
        }
    }

    // ── Pipeline ──────────────────────────────────────────────────────────

    /// Jumps to `target` in the current state (ARM stays ARM, Thumb stays
    /// Thumb) and refills the pipeline.
    fn jump(&mut self, bus: &mut Bus, target: u32) {
        if self.thumb() {
            let pc = target & !1;
            self.pipeline[0] = u32::from(bus.fetch16(pc, Access::NonSeq));
            self.pipeline[1] = u32::from(bus.fetch16(pc.wrapping_add(2), Access::Seq));
            self.regs[15] = pc.wrapping_add(4);
        } else {
            let pc = target & !3;
            self.pipeline[0] = bus.fetch32(pc, Access::NonSeq);
            self.pipeline[1] = bus.fetch32(pc.wrapping_add(4), Access::Seq);
            self.regs[15] = pc.wrapping_add(8);
        }
        self.fetch_access = Access::Seq;
        self.flushed = true;
    }

    /// BX: jumps, switching to Thumb if bit 0 of the target is set.
    fn branch_exchange(&mut self, bus: &mut Bus, target: u32) {
        self.set_flag(FLAG_T, target & 1 != 0);
        self.jump(bus, target);
    }

    /// Writes a register; writing r15 is a jump.
    fn set_reg(&mut self, bus: &mut Bus, r: usize, value: u32) {
        if r == 15 {
            self.jump(bus, value);
        } else {
            self.regs[r] = value;
        }
    }

    /// After a data access or internal cycles the bus has moved away, so the
    /// next fetch is non-sequential.
    pub(crate) fn data_access_done(&mut self) {
        self.fetch_access = Access::NonSeq;
    }

    // ── Flags ─────────────────────────────────────────────────────────────

    fn flag(&self, flag: u32) -> bool {
        self.cpsr & flag != 0
    }

    fn set_flag(&mut self, flag: u32, on: bool) {
        if on {
            self.cpsr |= flag;
        } else {
            self.cpsr &= !flag;
        }
    }

    fn set_nz(&mut self, result: u32) {
        self.set_flag(FLAG_N, result >> 31 != 0);
        self.set_flag(FLAG_Z, result == 0);
    }

    fn set_nzcv(&mut self, result: u32, carry: bool, overflow: bool) {
        self.set_nz(result);
        self.set_flag(FLAG_C, carry);
        self.set_flag(FLAG_V, overflow);
    }

    /// The condition field (top 4 bits of an ARM instruction, or of a Thumb
    /// conditional branch).
    fn condition_passed(&self, cond: u32) -> bool {
        let n = self.flag(FLAG_N);
        let z = self.flag(FLAG_Z);
        let c = self.flag(FLAG_C);
        let v = self.flag(FLAG_V);
        match cond {
            0x0 => z,            // EQ
            0x1 => !z,           // NE
            0x2 => c,            // CS
            0x3 => !c,           // CC
            0x4 => n,            // MI
            0x5 => !n,           // PL
            0x6 => v,            // VS
            0x7 => !v,           // VC
            0x8 => c && !z,      // HI
            0x9 => !c || z,      // LS
            0xA => n == v,       // GE
            0xB => n != v,       // LT
            0xC => !z && n == v, // GT
            0xD => z || n != v,  // LE
            0xE => true,         // AL
            _ => false,          // NV: never, on ARMv4
        }
    }

    // ── Modes and banked registers ────────────────────────────────────────

    fn set_mode(&mut self, new: Mode) {
        let old = self.mode();
        if old.bank() != new.bank() {
            self.banked_sp_lr[old.bank()] = [self.regs[13], self.regs[14]];
            [self.regs[13], self.regs[14]] = self.banked_sp_lr[new.bank()];
        }
        if (old == Mode::Fiq) != (new == Mode::Fiq) {
            let (save, load) = if new == Mode::Fiq {
                (&mut self.other_r8_r12, &self.fiq_r8_r12)
            } else {
                (&mut self.fiq_r8_r12, &self.other_r8_r12)
            };
            save.copy_from_slice(&self.regs[8..13]);
            self.regs[8..13].copy_from_slice(load);
        }
        self.cpsr = (self.cpsr & !MODE_MASK) | new as u32;
    }

    /// Writes CPSR, switching register banks if the mode changes.
    fn set_cpsr(&mut self, value: u32) {
        match Mode::from_bits(value) {
            Some(mode) => {
                self.set_mode(mode);
                self.cpsr = value;
            }
            None => {
                warn_once!(
                    "CPSR written with invalid mode bits {:#04X}; mode kept",
                    value & MODE_MASK
                );
                self.cpsr = (value & !MODE_MASK) | (self.cpsr & MODE_MASK);
            }
        }
    }

    /// The current mode's SPSR. User and System have none: they read CPSR.
    fn spsr(&self) -> u32 {
        match self.mode().bank() {
            0 => self.cpsr,
            bank => self.spsr[bank],
        }
    }

    fn set_spsr(&mut self, value: u32) {
        let bank = self.mode().bank();
        if bank != 0 {
            self.spsr[bank] = value;
        }
    }

    /// CPSR = SPSR, as exception returns do.
    fn restore_cpsr(&mut self) {
        let spsr = self.spsr();
        self.set_cpsr(spsr);
    }

    /// Reads a User-mode register whatever the current mode (LDM/STM with the
    /// S bit).
    fn user_reg(&self, r: usize) -> u32 {
        let mode = self.mode();
        match r {
            8..=12 if mode == Mode::Fiq => self.other_r8_r12[r - 8],
            13 | 14 if mode.bank() != 0 => self.banked_sp_lr[0][r - 13],
            _ => self.regs[r],
        }
    }

    fn set_user_reg(&mut self, r: usize, value: u32) {
        let mode = self.mode();
        match r {
            8..=12 if mode == Mode::Fiq => self.other_r8_r12[r - 8] = value,
            13 | 14 if mode.bank() != 0 => self.banked_sp_lr[0][r - 13] = value,
            _ => self.regs[r] = value,
        }
    }
}

/// A word load as the ARM7 does it: a misaligned address loads the aligned
/// word, rotated so the addressed byte ends up at the bottom.
fn read32_rotated(bus: &mut Bus, addr: u32, access: Access) -> u32 {
    bus.read32(addr, access).rotate_right((addr & 3) * 8)
}

/// Internal cycles a multiply takes: the multiplier works through `rs` 8 bits
/// at a time and stops early when the remaining top bytes are all zeros (or,
/// for signed multiplies, all ones).
fn multiply_cycles(rs: u32, signed: bool) -> u32 {
    let done = |mask: u32| rs & mask == 0 || (signed && rs & mask == mask);
    if done(0xFFFF_FF00) {
        1
    } else if done(0xFFFF_0000) {
        2
    } else if done(0xFF00_0000) {
        3
    } else {
        4
    }
}
