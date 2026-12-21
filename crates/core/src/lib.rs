//! Dpad's Game Boy Advance emulator core.
//!
//! Rule: **no UI code here.** The core takes a ROM and button states and
//! produces frames, audio samples and save data. The app (`src-tauri`) and
//! the headless runner (`crates/cli`) are its only users.
//!
//! Hardware reference: GBATEK (problemkaputt.de/gbatek.htm). The core was
//! first written for v2 and kept for Dpad (docs/plan.md).
//!
//! How the parts fit:
//! - [`Gba`] owns the [`cpu::Cpu`] and the [`bus::Bus`].
//! - The bus owns everything the CPU can reach (memory, I/O registers, the
//!   cartridge) and the [`scheduler::Scheduler`], the one clock of the system.
//!   Every memory access moves that clock forward by its true cost
//!   ([`waitstates`]).

#[macro_use]
mod log;

mod apu;
mod bus;
mod cartridge;
mod cpu;
mod dma;
mod eeprom;
mod link;
mod ppu;
mod prefetch;
mod rtc;
mod save;
mod scheduler;
mod state;
mod timers;
mod waitstates;

pub use cartridge::{Header, LoadError};
pub use cpu::CpuState;
pub use cpu::disasm;
pub use link::Link;
pub use ppu::{FRAME_BYTES, HEIGHT as SCREEN_HEIGHT, WIDTH as SCREEN_WIDTH};
pub use rtc::ClockTime;
pub use save::{SaveError, SaveType};
pub use state::{State, StateError};

use bus::Bus;
use cartridge::Cartridge;
use cpu::Cpu;
use serde::{Deserialize, Serialize};

/// The buttons, as bits for [`Gba::set_buttons`] (the order of the
/// hardware's `KEYINPUT` register).
pub mod buttons {
    pub const A: u16 = 1 << 0;
    pub const B: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const RIGHT: u16 = 1 << 4;
    pub const LEFT: u16 = 1 << 5;
    pub const UP: u16 = 1 << 6;
    pub const DOWN: u16 = 1 << 7;
    pub const R: u16 = 1 << 8;
    pub const L: u16 = 1 << 9;
    pub const ALL: u16 = 0x03FF;
}

/// The CPU clock: 2^24 cycles per second.
pub const CPU_HZ: u64 = 16_777_216;

/// CPU cycles in one frame: 228 scanlines × 1232 cycles = 280,896 (about
/// 59.73 frames per second).
pub const CYCLES_PER_FRAME: u64 = 228 * ppu::CYCLES_PER_LINE;

/// What the scheduler can wake up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Event {
    /// The screen reaches HBlank on the current line.
    HBlank,
    /// The screen starts the next line.
    HDraw,
    /// Timer 0–3 passes `0xFFFF`.
    TimerOverflow(u8),
    /// An output sample of sound is due.
    AudioSample,
    /// The sound's 512 Hz frame sequencer steps (lengths, sweep, envelopes).
    AudioSequencer,
    /// A transfer through the link cable is over. (Last: the order is part of
    /// save states.)
    LinkDone,
}

/// A Game Boy Advance with a cartridge inserted.
#[derive(Serialize, Deserialize)]
pub struct Gba {
    cpu: Cpu,
    bus: Bus,
}

impl Gba {
    /// Inserts a ROM and powers on. Fails if the file isn't a GBA game (see
    /// [`LoadError`]).
    pub fn new(rom: Vec<u8>) -> Result<Self, LoadError> {
        let cartridge = Cartridge::new(rom)?;
        let mut bus = Bus::new(cartridge);
        let cpu = Cpu::new_skip_bios(&mut bus);
        Ok(Self { cpu, bus })
    }

    /// The cartridge header: title, game code (e.g. `BPGE`), maker, version.
    pub fn header(&self) -> &Header {
        self.bus.cartridge().header()
    }

    /// Runs until the next frame is complete (VBlank starts); [`Gba::frame`]
    /// then holds it.
    pub fn run_frame(&mut self) {
        loop {
            self.step();
            if self.bus.take_frame_ready() {
                return;
            }
        }
    }

    /// The game's save chip, found from the ROM's contents.
    pub fn save_type(&self) -> SaveType {
        self.bus.save.kind()
    }

    /// The save chip's contents: what goes in the `.sav` file. Empty when
    /// the game has no save chip we emulate.
    pub fn save_data(&self) -> &[u8] {
        self.bus.save.data()
    }

    /// Loads a `.sav` file's contents. Load it before running the game;
    /// it is refused if it isn't the size of this game's save chip.
    pub fn load_save(&mut self, bytes: &[u8]) -> Result<(), SaveError> {
        self.bus.save.load(bytes)
    }

    /// Whether the game changed its save since the last call: time to write
    /// the `.sav` file (soon, not necessarily now).
    pub fn take_save_dirty(&mut self) -> bool {
        self.bus.save.take_dirty()
    }

    /// Whether the cartridge has a real-time clock (Pokémon Ruby, Sapphire,
    /// Emerald…): the host should keep it set with [`Gba::set_clock`].
    pub fn has_clock(&self) -> bool {
        self.bus.cartridge().rtc.is_some()
    }

    /// Tells the cartridge's clock the time (the host's local time, about
    /// once a second). Does nothing if it has none.
    pub fn set_clock(&mut self, now: ClockTime) {
        if let Some(rtc) = self.bus.cartridge_mut().rtc.as_mut() {
            rtc.set_time(now);
        }
    }

    /// Sets which buttons are held down: an OR of [`buttons`] constants.
    /// They stay held until the next call.
    pub fn set_buttons(&mut self, pressed: u16) {
        self.bus.set_buttons(pressed);
    }

    /// Starts producing sound at `rate` stereo samples per second (usually
    /// the sound card's rate, e.g. 48,000). 0 stops it. Until this is
    /// called the game runs silent, which is what the CLI and most tests
    /// want.
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.bus.set_sample_rate(rate);
    }

    /// Runs until at least `count` stereo samples are waiting: what the
    /// sound card's callback calls. Frames complete along the way;
    /// [`Gba::take_frame_ready`] says when one has.
    ///
    /// Panics if no sample rate is set.
    pub fn run_until_samples(&mut self, count: usize) {
        assert!(
            self.bus.apu.has_output(),
            "run_until_samples needs set_sample_rate first"
        );
        while self.bus.apu.samples_ready() < count {
            self.step();
        }
    }

    /// Takes the waiting sound samples: stereo, interleaved left then right,
    /// from −1.0 to 1.0.
    pub fn drain_audio(&mut self) -> std::vec::Drain<'_, f32> {
        self.bus.apu.drain()
    }

    /// Whether a frame was completed since the last call ([`Gba::frame`]
    /// then holds it). [`Gba::run_frame`] uses this itself.
    pub fn take_frame_ready(&mut self) -> bool {
        self.bus.take_frame_ready()
    }

    /// The last completed frame: 240×160 pixels, RGBA, row by row.
    pub fn frame(&self) -> &[u8] {
        self.bus.frame()
    }

    /// One instruction, an interrupt entry, a DMA, or a stretch of halted
    /// time.
    fn step(&mut self) {
        // A DMA takes the bus: the CPU waits, halted or not.
        if self.bus.dma_active() {
            self.bus.run_dma();
            self.cpu.data_access_done(); // the bus moved away: next fetch is N
            self.handle_events();
            return;
        }
        // A long BIOS function's time, which an interrupt ends early.
        if let Some(until) = self.cpu.bios_until {
            let interrupted = self.bus.irq_line() && !self.cpu.irq_disabled();
            if interrupted || self.bus.now() >= until {
                self.cpu.bios_until = None;
            } else {
                let wake = self
                    .bus
                    .scheduler
                    .next_at()
                    .map_or(until, |at| at.min(until));
                self.bus.idle_until(wake);
                self.handle_events();
                return;
            }
        }
        if self.bus.take_halt_request() {
            self.cpu.halted = true;
        }
        if self.cpu.halted {
            if self.bus.interrupt_waiting() {
                self.cpu.halted = false;
            } else {
                // Nothing runs until an interrupt, and only an alarm can
                // raise one: skip straight to the next. (The screen always
                // has one booked.)
                if let Some(wake) = self.bus.scheduler.next_at() {
                    self.bus.idle_until(wake);
                }
                self.handle_events();
                return;
            }
        }
        if self.bus.irq_line() && !self.cpu.irq_disabled() {
            self.cpu.interrupt(&mut self.bus);
        }
        self.cpu.step(&mut self.bus);
        self.handle_events();
    }

    /// Fires every alarm that is due.
    fn handle_events(&mut self) {
        while let Some((event, due)) = self.bus.scheduler.pop_due() {
            match event {
                Event::HBlank | Event::HDraw => self.bus.video_event(event, due),
                Event::TimerOverflow(i) => self.bus.timer_overflow(usize::from(i), due),
                Event::AudioSample | Event::AudioSequencer => self.bus.audio_event(event, due),
                Event::LinkDone => self.bus.link_done(),
            }
        }
    }

    /// The CPU registers, for the debugger, the CLI and tests.
    pub fn cpu_state(&self) -> CpuState {
        self.cpu.state()
    }

    /// Debugger: runs one step: an instruction, an interrupt entry, a DMA,
    /// or a stretch of halted time.
    pub fn step_once(&mut self) {
        self.step();
    }

    /// Debugger: reads memory without touching anything (no timing, no
    /// open-bus updates).
    pub fn peek32(&self, addr: u32) -> u32 {
        self.bus.peek32(addr)
    }

    pub fn peek16(&self, addr: u32) -> u16 {
        self.bus.peek16(addr)
    }

    /// Debugger: `count` instructions from `addr`, in the CPU's current
    /// state (ARM or Thumb), read without side effects. A Thumb `bl` whose
    /// halves are both in view reads as one call on its first line.
    pub fn disassemble(&self, addr: u32, count: usize) -> Vec<Disassembled> {
        let thumb = self.cpu.state().cpsr & (1 << 5) != 0;
        let size = if thumb { 2 } else { 4 };
        let at = |i: usize| addr.wrapping_add((i as u32).wrapping_mul(size));
        (0..count)
            .map(|i| {
                let place = at(i);
                if !thumb {
                    let op = self.peek32(place);
                    return Disassembled {
                        addr: place,
                        raw: op,
                        text: disasm::arm(op, place),
                    };
                }
                let op = self.peek16(place);
                let text = if disasm::thumb_bl_first(op)
                    && disasm::thumb_bl_second(self.peek16(at(i + 1)))
                {
                    disasm::thumb_bl(op, self.peek16(at(i + 1)), place)
                } else if disasm::thumb_bl_second(op)
                    && i > 0
                    && disasm::thumb_bl_first(self.peek16(at(i - 1)))
                {
                    "; (second half of bl)".into()
                } else {
                    disasm::thumb(op, place)
                };
                Disassembled {
                    addr: place,
                    raw: u32::from(op),
                    text,
                }
            })
            .collect()
    }

    /// The current cycle since power-on.
    pub fn cycles(&self) -> u64 {
        self.bus.now()
    }
}

/// One disassembled instruction ([`Gba::disassemble`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disassembled {
    pub addr: u32,
    /// The instruction as stored (16 bits in Thumb).
    pub raw: u32,
    pub text: String,
}

#[cfg(test)]
mod tests {
    //! Interrupts, halt, IntrWait, DMA and timers through the whole machine.
    //! Some tests raise interrupts by hand rather than wait for the hardware.

    use super::*;
    use crate::bus::irq;
    use crate::cartridge::test_rom;
    use crate::waitstates::Access;

    /// Builds a machine with ARM `code` at the start of the ROM (word i at
    /// ROM + 4i). Zero words are left out, so code can have gaps.
    fn machine(code: &[u32]) -> Gba {
        let mut rom = test_rom(0x400);
        for (i, word) in code.iter().enumerate() {
            rom[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        assert!(code.len() * 4 <= 0xA0, "test code runs into the header");
        Gba::new(rom).unwrap()
    }

    fn steps(gba: &mut Gba, n: usize) {
        for _ in 0..n {
            gba.step();
        }
    }

    /// Sets the game's IRQ handler (at ROM + 0x40), enables VBlank in IE.
    /// r0 = 0x0400_0000 and r3 = 0x0400_0200 afterwards.
    const SETUP: [u32; 8] = [
        0xE3A0_0301, // 00 mov   r0, #0x04000000
        0xE28F_1034, // 04 add   r1, pc, #0x34        → handler at ROM + 0x40
        0xE3A0_2403, // 08 mov   r2, #0x03000000
        0xE282_2C7F, // 0C add   r2, r2, #0x7F00
        0xE582_10FC, // 10 str   r1, [r2, #0xFC]      → 0x03007FFC
        0xE3A0_1001, // 14 mov   r1, #1
        0xE280_3C02, // 18 add   r3, r0, #0x200
        0xE1C3_10B0, // 1C strh  r1, [r3]             → IE = VBlank
    ];

    /// A handler that counts in r6 and acknowledges VBlank in IF.
    const COUNTING_HANDLER: [u32; 6] = [
        0xE286_6001, // 40 add   r6, r6, #1
        0xE3A0_0301, // 44 mov   r0, #0x04000000
        0xE280_0C02, // 48 add   r0, r0, #0x200
        0xE3A0_1001, // 4C mov   r1, #1
        0xE1C0_10B2, // 50 strh  r1, [r0, #2]         → IF = 1: acknowledged
        0xE12F_FF1E, // 54 bx    lr
    ];

    fn program(main: &[u32], handler: &[u32]) -> Vec<u32> {
        let mut code = SETUP.to_vec();
        code.extend_from_slice(main);
        code.resize(0x40 / 4, 0);
        code.extend_from_slice(handler);
        code
    }

    #[test]
    fn an_interrupt_runs_the_games_handler_and_returns() {
        let code = program(
            &[
                0xE583_1008, // 20 str   r1, [r3, #8]   → IME = 1
                0xE285_5001, // 24 loop: add r5, r5, #1
                0xEAFF_FFFD, // 28 b     loop
            ],
            &COUNTING_HANDLER,
        );
        let mut gba = machine(&code);
        steps(&mut gba, 30);
        let before = gba.cpu_state().regs[5];
        assert!(before > 0, "the main loop runs");

        gba.bus.request_interrupt(irq::VBLANK);
        steps(&mut gba, 40);
        let s = gba.cpu_state();
        assert_eq!(s.regs[6], 1, "the handler ran once");
        assert_eq!(s.cpsr & 0x1F, 0x1F, "back in System mode");
        assert!(s.regs[5] > before, "the main loop carries on");
        assert!(!gba.bus.interrupt_waiting(), "IF was acknowledged");
        // The BIOS stub's registers were restored: r0 is back to 0x04000000.
        assert_eq!(s.regs[0], 0x0400_0000);
    }

    #[test]
    fn no_interrupt_while_ime_is_off() {
        let code = program(
            &[
                0xE285_5001, // 20 loop: add r5, r5, #1
                0xEAFF_FFFD, // 24 b     loop
            ],
            &COUNTING_HANDLER,
        );
        let mut gba = machine(&code);
        gba.bus.request_interrupt(irq::VBLANK);
        steps(&mut gba, 100);
        assert_eq!(gba.cpu_state().regs[6], 0);
    }

    #[test]
    fn halt_sleeps_until_an_enabled_interrupt_even_with_ime_off() {
        let code = program(
            &[
                0xE280_3C03, // 20 add   r3, r0, #0x300
                0xE5C3_1001, // 24 strb  r1, [r3, #1]   → HALTCNT: halt
                0xE285_5001, // 28 add   r5, r5, #1
                0xEAFF_FFFE, // 2C b     .
            ],
            &COUNTING_HANDLER,
        );
        let mut gba = machine(&code);
        gba.run_frame();
        assert!(gba.cpu.halted);
        assert_eq!(gba.cpu_state().regs[5], 0, "nothing ran while halted");
        // Halted time is skipped from alarm to alarm, so the frame ends
        // exactly when VBlank starts: line 160.
        assert_eq!(gba.cycles(), 160 * ppu::CYCLES_PER_LINE);

        gba.bus.request_interrupt(irq::VBLANK);
        steps(&mut gba, 3);
        assert!(!gba.cpu.halted);
        assert_eq!(gba.cpu_state().regs[5], 1, "woke and carried on");
        assert_eq!(gba.cpu_state().regs[6], 0, "IME is off: no handler");
    }

    #[test]
    fn vblank_intr_wait_sleeps_until_the_handler_flags_vblank() {
        // A handler that acknowledges IF *and* sets the BIOS flag at
        // 0x03007FF8, as games do for IntrWait.
        let handler = [
            0xE3A0_0301, // 40 mov   r0, #0x04000000
            0xE280_0C02, // 44 add   r0, r0, #0x200
            0xE3A0_1001, // 48 mov   r1, #1
            0xE1C0_10B2, // 4C strh  r1, [r0, #2]       → IF = 1
            0xE3A0_2403, // 50 mov   r2, #0x03000000
            0xE282_2C7F, // 54 add   r2, r2, #0x7F00
            0xE1D2_3FB8, // 58 ldrh  r3, [r2, #0xF8]
            0xE383_3001, // 5C orr   r3, r3, #1
            0xE1C2_3FB8, // 60 strh  r3, [r2, #0xF8]    → BIOS flag: VBlank
            0xE12F_FF1E, // 64 bx    lr
        ];
        let code = program(
            &[
                0xEF05_0000, // 20 wait: swi 0x05       (VBlankIntrWait)
                0xE285_5001, // 24 add   r5, r5, #1
                0xEAFF_FFFC, // 28 b     wait
            ],
            &handler,
        );
        let mut gba = machine(&code);
        gba.run_frame();
        assert!(gba.cpu.halted, "waiting for VBlank");
        assert_eq!(gba.cpu_state().regs[5], 0);

        for frame in 1..=3 {
            gba.bus.request_interrupt(irq::VBLANK);
            gba.run_frame();
            assert_eq!(
                gba.cpu_state().regs[5],
                frame,
                "one pass of the loop per VBlank"
            );
            assert!(gba.cpu.halted, "waiting again");
        }
    }

    #[test]
    fn intr_wait_ignores_interrupts_the_handler_did_not_flag() {
        // The counting handler acknowledges IF but never sets the BIOS flag,
        // so the wait must go on.
        let code = program(
            &[
                0xEF05_0000, // 20 wait: swi 0x05
                0xE285_5001, // 24 add   r5, r5, #1
                0xEAFF_FFFC, // 28 b     wait
            ],
            &COUNTING_HANDLER,
        );
        let mut gba = machine(&code);
        gba.run_frame();
        gba.bus.request_interrupt(irq::VBLANK);
        gba.run_frame();
        let s = gba.cpu_state();
        assert_eq!(s.regs[6], 1, "the handler ran");
        assert_eq!(s.regs[5], 0, "but the wait goes on");
        assert!(gba.cpu.halted);
    }

    /// A ROM that only loops (`b .`); the tests drive the hardware directly.
    fn idle_machine() -> Gba {
        machine(&[0xEAFF_FFFE])
    }

    #[test]
    fn hblank_dma_runs_once_per_visible_line() {
        let mut gba = idle_machine();
        gba.bus.write16(0x0300_0000, 0xBEEF, Access::NonSeq);
        // DMA 0: one halfword per HBlank, repeat, from a fixed source to
        // EWRAM counting up: line n writes halfword n.
        gba.bus.write32(0x0400_00B0, 0x0300_0000, Access::NonSeq);
        gba.bus.write32(0x0400_00B4, 0x0200_0000, Access::NonSeq);
        gba.bus.write32(
            0x0400_00B8,
            1 | (0x8000 | 2 << 12 | 1 << 9 | 2 << 7) << 16,
            Access::NonSeq,
        );

        let written = |gba: &Gba| {
            (0..400)
                .filter(|n| gba.bus.peek16(0x0200_0000 + n * 2) == 0xBEEF)
                .count()
        };
        gba.run_frame();
        assert_eq!(written(&gba), 160, "lines 0–159 of the first frame");
        gba.run_frame();
        assert_eq!(
            written(&gba),
            320,
            "none during VBlank, 160 more next frame"
        );
    }

    #[test]
    fn vblank_dma_runs_once_per_frame() {
        let mut gba = idle_machine();
        gba.bus.write16(0x0300_0000, 0xF00D, Access::NonSeq);
        gba.bus.write32(0x0400_00C8, 0x0300_0000, Access::NonSeq); // DMA 1
        gba.bus.write32(0x0400_00CC, 0x0200_0000, Access::NonSeq);
        gba.bus.write32(
            0x0400_00D0,
            1 | (0x8000 | 1 << 12 | 1 << 9 | 2 << 7) << 16,
            Access::NonSeq,
        );

        let written = |gba: &Gba| {
            (0..8)
                .filter(|n| gba.bus.peek16(0x0200_0000 + n * 2) == 0xF00D)
                .count()
        };
        for frame in 1..=3 {
            gba.run_frame(); // ends as VBlank starts...
            steps(&mut gba, 1); // ...and the DMA runs before the next instruction
            assert_eq!(written(&gba), frame);
        }
    }

    #[test]
    fn a_timer_overflow_wakes_a_halted_cpu() {
        let code = [
            0xE3A0_0301, // 00 mov   r0, #0x04000000
            0xE280_3C03, // 04 add   r3, r0, #0x300
            0xE5C3_0001, // 08 strb  r0, [r3, #1]   → HALTCNT: halt
            0xE285_5001, // 0C add   r5, r5, #1
            0xEAFF_FFFE, // 10 b     .
        ];
        let mut gba = machine(&code);
        gba.bus
            .write16(0x0400_0200, irq::TIMER0 << 1, Access::NonSeq); // IE: timer 1
        gba.bus.write16(0x0400_0104, 0xFF00, Access::NonSeq); // reload
        gba.bus.write16(0x0400_0106, 0x00C0, Access::NonSeq); // enable, IRQ, every cycle
        let started = gba.cycles();

        steps(&mut gba, 3);
        steps(&mut gba, 1); // halts, and the clock jumps to the next alarm
        assert!(gba.cpu.halted);
        assert_eq!(
            gba.cycles(),
            started + 0x100,
            "exactly when the timer overflows"
        );
        steps(&mut gba, 1);
        assert!(!gba.cpu.halted);
        assert_eq!(gba.cpu_state().regs[5], 1, "woke and carried on");
    }

    #[test]
    fn timer_registers_read_the_running_counter() {
        let mut gba = idle_machine();
        gba.bus.write16(0x0400_0100, 0x1000, Access::NonSeq);
        gba.bus.write16(0x0400_0102, 0x0080, Access::NonSeq);
        gba.bus.idle(100);
        assert_eq!(gba.bus.peek16(0x0400_0100), 0x1000 + 100);
        assert_eq!(gba.bus.peek16(0x0400_0102), 0x0080);
    }

    #[test]
    fn keyinput_reads_released_buttons_as_1() {
        let mut gba = idle_machine();
        assert_eq!(gba.bus.peek16(0x0400_0130), 0x03FF, "nothing pressed");
        gba.set_buttons(buttons::A | buttons::START);
        assert_eq!(
            gba.bus.peek16(0x0400_0130),
            0x03FF & !(buttons::A | buttons::START)
        );
        gba.bus.write16(0x0400_0130, 0, Access::NonSeq);
        assert_eq!(gba.bus.peek16(0x0400_0130), 0x03F6, "read-only");
    }

    #[test]
    fn keypad_interrupt_for_any_or_all_watched_buttons() {
        let mut gba = idle_machine();
        gba.bus.write16(0x0400_0200, irq::KEYPAD, Access::NonSeq); // IE
        let ack = |gba: &mut Gba| gba.bus.write16(0x0400_0202, irq::KEYPAD, Access::NonSeq);

        // Any of A or B.
        gba.bus.write16(
            0x0400_0132,
            buttons::A | buttons::B | 1 << 14,
            Access::NonSeq,
        );
        assert!(!gba.bus.interrupt_waiting());
        gba.set_buttons(buttons::B);
        assert!(gba.bus.interrupt_waiting());
        ack(&mut gba);

        // All of A and B: B alone isn't enough.
        gba.set_buttons(0);
        gba.bus.write16(
            0x0400_0132,
            buttons::A | buttons::B | 3 << 14,
            Access::NonSeq,
        );
        gba.set_buttons(buttons::B);
        assert!(!gba.bus.interrupt_waiting());
        gba.set_buttons(buttons::A | buttons::B);
        assert!(gba.bus.interrupt_waiting());
    }

    #[test]
    fn a_game_saves_through_the_bus() {
        let mut rom = test_rom(0x400);
        rom[0x200..0x209].copy_from_slice(b"SRAM_V113");
        let mut gba = Gba::new(rom).unwrap();
        assert_eq!(gba.save_type(), SaveType::Sram);
        gba.bus.write8(0x0E00_0004, 0x5A, Access::NonSeq);
        // A halfword write stores only the byte for its address.
        gba.bus.write16(0x0E00_0007, 0x1234, Access::NonSeq);
        assert_eq!(
            gba.bus.peek32(0x0E00_0004),
            0x5A5A_5A5A,
            "the byte repeated"
        );
        assert_eq!(gba.save_data()[4..8], [0x5A, 0xFF, 0xFF, 0x12]);
        assert!(gba.take_save_dirty());
    }

    /// Sends `bits` to the EEPROM with DMA 3, one halfword each, as games do.
    fn eeprom_dma_send(gba: &mut Gba, bits: &[u16]) {
        for (i, &bit) in bits.iter().enumerate() {
            gba.bus
                .write16(0x0300_0000 + 2 * i as u32, bit, Access::NonSeq);
        }
        gba.bus.write32(0x0400_00D4, 0x0300_0000, Access::NonSeq);
        gba.bus.write32(0x0400_00D8, 0x0D00_0000, Access::NonSeq);
        let control = 1u32 << 31; // enable, halfwords, now
        gba.bus
            .write32(0x0400_00DC, bits.len() as u32 | control, Access::NonSeq);
        gba.bus.run_dma();
    }

    fn bits_of(value: u64, count: u32) -> Vec<u16> {
        (0..count)
            .rev()
            .map(|i| ((value >> i) & 1) as u16)
            .collect()
    }

    #[test]
    fn a_game_saves_to_eeprom_with_dma() {
        let mut rom = test_rom(0x400);
        rom[0x200..0x20B].copy_from_slice(b"EEPROM_V124");
        let mut gba = Gba::new(rom).unwrap();
        assert_eq!(gba.save_type().to_string(), "EEPROM");

        // Write block 5 of a 512-byte chip: 73 bits.
        let mut request = bits_of(0b10, 2);
        request.extend(bits_of(5, 6));
        request.extend(bits_of(0xCAFE_F00D_1234_5678, 64));
        request.push(0);
        eeprom_dma_send(&mut gba, &request);
        assert!(gba.take_save_dirty());
        assert_eq!(gba.save_data().len(), 512, "sized by the DMA length");
        assert_eq!(gba.save_data()[40..42], [0xCA, 0xFE]);
        assert_eq!(gba.bus.read16(0x0D00_0000, Access::NonSeq), 1, "ready");

        // Read it back: 9 bits out, then 68 in (4 dummy, then the data).
        let mut request = bits_of(0b11, 2);
        request.extend(bits_of(5, 6));
        request.push(0);
        eeprom_dma_send(&mut gba, &request);
        gba.bus.write32(0x0400_00D4, 0x0D00_0000, Access::NonSeq);
        gba.bus.write32(0x0400_00D8, 0x0300_0400, Access::NonSeq);
        gba.bus.write32(0x0400_00DC, 68 | 1 << 31, Access::NonSeq);
        gba.bus.run_dma();
        let mut value = 0u64;
        for i in 4..68 {
            value = value << 1 | u64::from(gba.bus.peek16(0x0300_0400 + 2 * i) & 1);
        }
        assert_eq!(value, 0xCAFE_F00D_1234_5678);
    }

    #[test]
    fn the_clock_port_shows_only_when_readable() {
        let mut rom = test_rom(0x400);
        rom[0x200..0x208].copy_from_slice(b"SIIRTC_V");
        let mut gba = Gba::new(rom).unwrap();
        assert!(gba.has_clock());
        let rom_value = gba.bus.peek16(0x0800_00C6);
        gba.bus.write16(0x0800_00C6, 7, Access::NonSeq);
        assert_eq!(
            gba.bus.peek16(0x0800_00C6),
            rom_value,
            "the ROM, until readable"
        );
        gba.bus.write16(0x0800_00C8, 1, Access::NonSeq);
        assert_eq!(gba.bus.peek16(0x0800_00C6), 7);
        assert!(!Gba::new(test_rom(0x400)).unwrap().has_clock());
    }

    #[test]
    fn direct_sound_plays_from_a_dma_fed_queue() {
        let mut gba = idle_machine();
        // 256 bytes of "music" in EWRAM: 1, 2, 3, ...
        for i in 0..256u32 {
            gba.bus
                .write8(0x0200_0000 + i, (i + 1) as u8, Access::NonSeq);
        }
        gba.bus.write8(0x0400_0084, 0x80, Access::NonSeq); // SOUNDCNT_X: sound on
        gba.bus
            .write16(0x0400_0082, 0x0002 | 1 << 2 | 3 << 8, Access::NonSeq); // FIFO A: 100%, both sides, timer 0
        // DMA 1: EWRAM → FIFO A, repeat, sound FIFO start, words.
        gba.bus.write32(0x0400_00BC, 0x0200_0000, Access::NonSeq);
        gba.bus
            .write32(0x0400_00C0, apu::FIFO_A_ADDR, Access::NonSeq);
        gba.bus.write32(
            0x0400_00C4,
            4 | (0x8000 | 3 << 12 | 1 << 10 | 1 << 9 | 2 << 5) << 16,
            Access::NonSeq,
        );
        // Timer 0 overflows every 256 cycles.
        gba.bus.write16(0x0400_0100, 0xFF00, Access::NonSeq);
        gba.bus.write16(0x0400_0102, 0x0080, Access::NonSeq);

        let start = gba.cycles();
        while gba.cycles() < start + 256 * 40 {
            gba.step();
        }
        // ~40 overflows: the first found the queue empty and asked for 16
        // bytes; refills of 16 followed whenever it was half empty.
        let fetched = gba.bus.dma.channels[1].source - 0x0200_0000;
        assert!(
            fetched >= 48 && fetched.is_multiple_of(16),
            "DMA fetched {fetched} bytes"
        );
        let playing = gba.bus.apu.fifo_a_current();
        assert!(
            (35..=41).contains(&playing),
            "playing sample {playing} after ~40 overflows"
        );
    }

    #[test]
    fn run_until_samples_keeps_time() {
        let mut gba = idle_machine();
        gba.set_sample_rate(48_000);
        gba.run_until_samples(4800); // a tenth of a second
        assert!(gba.drain_audio().len() >= 2 * 4800);
        let tenth = CPU_HZ / 10;
        assert!(
            gba.cycles().abs_diff(tenth) < 1000,
            "{} cycles for 0.1 s",
            gba.cycles()
        );
    }

    #[test]
    fn unmapped_reads_return_the_last_fetched_instruction() {
        let code = [
            0xE3A0_0201, // 00 mov   r0, #0x10000000  (unmapped)
            0xE590_1000, // 04 ldr   r1, [r0]
            0xE1A0_0000, // 08 nop   ← fetched while the ldr executes
            0xEAFF_FFFE, // 0C b     .
        ];
        let mut gba = machine(&code);
        steps(&mut gba, 2);
        assert_eq!(
            gba.cpu_state().regs[1],
            0xEAFF_FFFE,
            "the word at the ldr's PC + 8"
        );
    }

    #[test]
    fn bios_reads_from_the_game_are_protected() {
        let code = [
            0xE3A0_0000, // 00 mov   r0, #0
            0xE590_1018, // 04 ldr   r1, [r0, #0x18]  (the IRQ stub)
            0xEAFF_FFFE, // 08 b     .
        ];
        let mut gba = machine(&code);
        steps(&mut gba, 2);
        assert_eq!(
            gba.cpu_state().regs[1],
            0xE129_F000,
            "the value left at start-up"
        );
    }
}
