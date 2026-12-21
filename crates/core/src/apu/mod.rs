//! The sound controller (GBATEK, "GBA Sound Controller").
//!
//! Six sources, mixed into one stereo output:
//! - the four Game Boy-style channels ([`psg`]): two squares, a wave
//!   channel and noise;
//! - **Direct Sound A and B**: 8-bit samples the game streams into a
//!   32-byte queue (FIFO). When the timer a FIFO follows (timer 0 or 1)
//!   overflows, the next sample plays; when a FIFO is half empty it asks
//!   DMA 1 or 2 to refill it. Most game music plays this way.
//!
//! Registers (from `0x0400_0060`): the channels' own (`SOUND1CNT_L` to
//! `SOUND4CNT_H`), then
//! - `SOUNDCNT_L` (`0x80`): Game Boy channels' volume and left/right routing;
//! - `SOUNDCNT_H` (`0x82`): volume ratios (Game Boy channels 25/50/100%,
//!   Direct Sound 50/100%), Direct Sound's routing, timers and FIFO resets;
//! - `SOUNDCNT_X` (`0x84`): the master switch, and "playing" flags;
//! - `SOUNDBIAS` (`0x88`): the level silence sits at (`0x200`);
//! - wave RAM (`0x90..0xA0`), FIFO A (`0xA0`), FIFO B (`0xA4`).
//!
//! **Output.** The GBA has no fixed output rate: it turns its mix into a
//! signal for the speaker. Every change of the mix goes to [`output`] with
//! its exact time, which makes smooth samples at the host's rate (usually
//! 48,000 Hz, set with [`Apu::set_sample_rate`]), one per scheduler alarm.
//! Samples are stereo `f32`, interleaved left, right, from −1.0 to 1.0.
//!
//! **Mixing**, per side: the Game Boy channels' sum (each −15..15) times
//! the master volume (1–8) and their ratio; each Direct Sound sample
//! (−128..127) times 2 (50%) or 4 (100%); plus the bias, clamped to the
//! 10-bit range 0–1023 as the hardware does. Both kinds reach about ±512
//! at full volume. Not modelled: `SOUNDBIAS`'s resolution setting (the
//! hardware's lower bit depths at higher output rates).

mod output;
mod psg;
#[cfg(test)]
mod tests;

use crate::scheduler::{Cycle, Scheduler};
use crate::{CPU_HZ, Event};
use output::Output;
use psg::{Noise, Square, Wave};
use serde::{Deserialize, Serialize};

/// Register offsets (from `0x0400_0000`) handled here: `0x60..0xA8`.
pub const FIRST_REG: usize = 0x60;
pub const END_REG: usize = 0xA8;

const REG_SOUNDCNT_L: usize = 0x80;
const REG_SOUNDCNT_H: usize = 0x82;
const REG_SOUNDCNT_X: usize = 0x84;
const REG_SOUNDBIAS: usize = 0x88;
const WAVE_RAM: usize = 0x90;
const FIFO_A: usize = 0xA0;
const FIFO_B: usize = 0xA4;

/// The bus addresses DMA writes to when refilling the FIFOs.
pub const FIFO_A_ADDR: u32 = 0x0400_00A0;
pub const FIFO_B_ADDR: u32 = 0x0400_00A4;

/// The frame sequencer runs at 512 Hz.
pub const SEQUENCER_CYCLES: u64 = CPU_HZ / 512;

/// The bits of each sound register that read back (the rest are write-only
/// or unused), per halfword from `0x60` (GBATEK).
const READ_MASKS: [u16; 20] = [
    0x007F, 0xFFC0, 0x4000, 0x0000, // SOUND1CNT_L/H/X, unused
    0xFFC0, 0x0000, 0x4000, 0x0000, // SOUND2CNT_L, unused, SOUND2CNT_H, unused
    0x00E0, 0xE000, 0x4000, 0x0000, // SOUND3CNT_L/H/X, unused
    0xFF00, 0x0000, 0x40FF, 0x0000, // SOUND4CNT_L, unused, SOUND4CNT_H, unused
    0xFF77, 0x770F, 0x0080, 0x0000, // SOUNDCNT_L/H/X, unused
];

/// A Direct Sound queue of 8-bit samples.
#[derive(Default, Serialize, Deserialize)]
struct Fifo {
    queue: std::collections::VecDeque<i8>,
    /// The sample playing now: held until the next timer overflow.
    current: i8,
}

impl Fifo {
    const CAPACITY: usize = 32;

    fn push(&mut self, byte: u8) {
        if self.queue.len() < Self::CAPACITY {
            self.queue.push_back(byte as i8);
        }
    }

    /// The timer ticked: play the next sample. Returns whether the queue
    /// is now half empty (time for a DMA refill).
    fn next(&mut self) -> bool {
        if let Some(sample) = self.queue.pop_front() {
            self.current = sample;
        }
        self.queue.len() <= Self::CAPACITY / 2
    }

    fn reset(&mut self) {
        self.queue.clear();
        self.current = 0;
    }
}

#[derive(Serialize, Deserialize)]
pub struct Apu {
    square1: Square,
    square2: Square,
    wave: Wave,
    noise: Noise,
    fifo: [Fifo; 2],
    /// The raw register bytes `0x60..0x90`, as written.
    regs: Box<[u8]>,
    /// `SOUNDCNT_X` bit 7.
    master_on: bool,
    /// Where the frame sequencer is (0–7).
    sequencer: u8,
    /// The channels have been run up to this cycle.
    last: Cycle,

    /// The samples for the host (`None`: no output, e.g. the CLI).
    #[serde(skip)]
    output: Option<Output>,
    /// Samples made and not yet collected (interleaved left, right).
    #[serde(skip)]
    samples: Vec<f32>,
}

impl Apu {
    pub fn new() -> Self {
        let mut apu = Self {
            square1: Square::default(),
            square2: Square::default(),
            wave: Wave::default(),
            noise: Noise::default(),
            fifo: [Fifo::default(), Fifo::default()],
            regs: Box::new([0; 0x30]),
            master_on: false,
            sequencer: 0,
            last: 0,
            output: None,
            samples: Vec::new(),
        };
        // Silence sits in the middle of the 10-bit range.
        apu.regs[REG_SOUNDBIAS - FIRST_REG..REG_SOUNDBIAS - FIRST_REG + 2]
            .copy_from_slice(&0x200u16.to_le_bytes());
        apu
    }

    fn reg16(&self, offset: usize) -> u16 {
        let i = offset - FIRST_REG;
        u16::from_le_bytes([self.regs[i], self.regs[i + 1]])
    }

    /// Runs the channels' waveforms up to cycle `now`.
    fn catch_up(&mut self, now: Cycle) {
        if now <= self.last {
            return;
        }
        // With sound on, stop at every step of every waveform, so the output
        // gets each one's exact time.
        while self.output.is_some() {
            let step = self
                .square1
                .next_step()
                .min(self.square2.next_step())
                .min(self.wave.next_step())
                .min(self.noise.next_step());
            if step > now - self.last {
                break;
            }
            self.advance(step);
            self.level_changed(self.last);
        }
        self.advance(now - self.last);
    }

    fn advance(&mut self, cycles: u64) {
        self.last += cycles;
        self.square1.advance(cycles);
        self.square2.advance(cycles);
        self.wave.advance(cycles);
        self.noise.advance(cycles);
    }

    /// Something that may change the mix happened at cycle `at`.
    fn level_changed(&mut self, at: Cycle) {
        if self.output.is_some() {
            let level = self.mix();
            if let Some(output) = &mut self.output {
                output.step(level, at);
            }
        }
    }

    // ── The scheduler's alarms ────────────────────────────────────────────

    /// The 512 Hz frame sequencer: length timers, sweep, envelopes.
    pub fn sequencer_step(&mut self, due: Cycle) {
        self.catch_up(due);
        let step = self.sequencer;
        self.sequencer = (step + 1) % 8;
        if step.is_multiple_of(2) {
            self.square1.clock_length();
            self.square2.clock_length();
            self.wave.clock_length();
            self.noise.clock_length();
        }
        if step == 2 || step == 6 {
            self.square1.clock_sweep();
        }
        if step == 7 {
            self.square1.clock_envelope();
            self.square2.clock_envelope();
            self.noise.clock_envelope();
        }
        self.level_changed(due);
    }

    /// Starts producing samples at `rate` per second (or stops, with 0).
    pub fn set_sample_rate(&mut self, rate: u32, scheduler: &mut Scheduler<Event>) {
        scheduler.cancel(|e| *e == Event::AudioSample);
        let now = scheduler.now();
        self.catch_up(now);
        self.samples.clear();
        self.output = (rate > 0).then(|| Output::new(rate, now));
        self.level_changed(now);
        if let Some(output) = &self.output {
            scheduler.schedule_at(output.next_at(), Event::AudioSample);
        }
    }

    /// An output sample is due: make it, book the next.
    pub fn sample(&mut self, due: Cycle, scheduler: &mut Scheduler<Event>) {
        self.catch_up(due);
        if let Some(output) = &mut self.output {
            self.samples.extend(output.emit());
            // Nobody is collecting (a long run without drain_audio): keep
            // the last second rather than grow without end.
            let second = 2 * output.rate as usize;
            if self.samples.len() > 2 * second {
                self.samples.drain(..second);
            }
            scheduler.schedule_at(output.next_at(), Event::AudioSample);
        }
    }

    /// The sample FIFO A is playing (for tests).
    #[cfg(test)]
    pub fn fifo_a_current(&self) -> i8 {
        self.fifo[0].current
    }

    /// The rate samples are made at; 0 if none are.
    pub fn sample_rate(&self) -> u32 {
        self.output.as_ref().map_or(0, |output| output.rate)
    }

    /// Whether a sample rate is set (samples are being made).
    pub fn has_output(&self) -> bool {
        self.output.is_some()
    }

    /// How many stereo samples are waiting.
    pub fn samples_ready(&self) -> usize {
        self.samples.len() / 2
    }

    /// Takes the waiting samples (interleaved left, right).
    pub fn drain(&mut self) -> std::vec::Drain<'_, f32> {
        self.samples.drain(..)
    }

    /// The mix right now (left, right): 512 is full volume.
    fn mix(&self) -> [i32; 2] {
        if !self.master_on {
            return [0, 0];
        }
        let cnt_l = self.reg16(REG_SOUNDCNT_L);
        let cnt_h = self.reg16(REG_SOUNDCNT_H);
        let bias = i32::from((self.reg16(REG_SOUNDBIAS) >> 1) & 0x1FF) * 2;
        let channels = [
            self.square1.output(),
            self.square2.output(),
            self.wave.output(),
            self.noise.output(),
        ];

        let side = |right: bool| -> i32 {
            let (enables, volume) = if right {
                (cnt_l >> 8, cnt_l & 7)
            } else {
                (cnt_l >> 12, (cnt_l >> 4) & 7)
            };
            let psg_sum: i32 = (0..4)
                .filter(|ch| enables & (1 << ch) != 0)
                .map(|ch| channels[ch])
                .sum();
            let mut total = psg_sum * (i32::from(volume) + 1);
            total = match cnt_h & 3 {
                0 => total / 4,
                1 => total / 2,
                _ => total,
            };
            for (n, fifo) in self.fifo.iter().enumerate() {
                let bits = cnt_h >> (8 + n * 4);
                let on = if right { bits & 1 != 0 } else { bits & 2 != 0 };
                if on {
                    let full = cnt_h & (1 << (2 + n)) != 0;
                    total += i32::from(fifo.current) * if full { 4 } else { 2 };
                }
            }
            (total + bias).clamp(0, 0x3FF) - bias
        };
        [side(false), side(true)]
    }

    // ── Direct Sound ──────────────────────────────────────────────────────

    /// Timer `timer` (0 or 1) overflowed at cycle `due`: each FIFO that
    /// follows it plays its next sample. Returns the FIFOs (bit 0 A, bit 1 B)
    /// that want a DMA refill.
    pub fn timer_overflow(&mut self, timer: usize, due: Cycle) -> u8 {
        self.catch_up(due);
        let cnt_h = self.reg16(REG_SOUNDCNT_H);
        let mut refill = 0;
        for (n, fifo) in self.fifo.iter_mut().enumerate() {
            let follows = usize::from((cnt_h >> (10 + n * 4)) & 1);
            if follows == timer && fifo.next() {
                refill |= 1 << n;
            }
        }
        self.level_changed(due);
        refill
    }

    // ── Registers ─────────────────────────────────────────────────────────

    pub fn read8(&self, offset: usize) -> u8 {
        match offset {
            WAVE_RAM..FIFO_A => self.wave.ram[self.cpu_wave_bank() * 16 + offset - WAVE_RAM],
            FIFO_A..END_REG => 0, // write-only
            REG_SOUNDCNT_X => {
                let playing = [
                    self.square1.on,
                    self.square2.on,
                    self.wave.on,
                    self.noise.on,
                ];
                let flags = playing
                    .iter()
                    .enumerate()
                    .fold(0, |f, (i, &on)| f | (u8::from(on) << i));
                u8::from(self.master_on) << 7 | flags
            }
            REG_SOUNDBIAS | 0x89 => {
                self.regs[offset - FIRST_REG] & if offset == REG_SOUNDBIAS { 0xFE } else { 0xC3 }
            }
            _ if offset < REG_SOUNDBIAS => {
                let mask = READ_MASKS[(offset - FIRST_REG) / 2];
                let byte = self.regs[offset - FIRST_REG];
                byte & if offset.is_multiple_of(2) {
                    mask as u8
                } else {
                    (mask >> 8) as u8
                }
            }
            _ => 0,
        }
    }

    /// Wave RAM as the CPU sees it: the bank that isn't playing.
    fn cpu_wave_bank(&self) -> usize {
        1 - self.wave.bank
    }

    pub fn write8(&mut self, offset: usize, value: u8, now: Cycle) {
        self.catch_up(now);
        self.write_reg(offset, value);
        self.level_changed(now);
    }

    fn write_reg(&mut self, offset: usize, value: u8) {
        match offset {
            WAVE_RAM..FIFO_A => {
                let i = self.cpu_wave_bank() * 16 + offset - WAVE_RAM;
                self.wave.ram[i] = value;
                return;
            }
            FIFO_A..FIFO_B => return self.fifo[0].push(value),
            FIFO_B..END_REG => return self.fifo[1].push(value),
            REG_SOUNDCNT_X => {
                let on = value & 0x80 != 0;
                if self.master_on && !on {
                    self.power_off();
                }
                self.master_on = on;
                return;
            }
            REG_SOUNDBIAS..WAVE_RAM => {
                self.regs[offset - FIRST_REG] = value;
                return;
            }
            _ => {}
        }
        // Everything below SOUNDCNT_X is locked while the sound is off,
        // except SOUNDCNT_H (the Direct Sound settings).
        let direct_sound = offset == REG_SOUNDCNT_H || offset == REG_SOUNDCNT_H + 1;
        if !self.master_on && !direct_sound {
            return;
        }
        self.regs[offset - FIRST_REG] = value;
        let length = |bits: u8, full: u16| full - u16::from(bits);
        match offset {
            0x60 => self.square1.sweep.write(value),
            0x62 => {
                self.square1.length.counter = length(value & 0x3F, 64);
                self.square1.duty = value >> 6;
            }
            0x63 => {
                self.square1.envelope.write(value);
                self.square1.on &= self.square1.envelope.dac_on();
            }
            0x64 => self.square1.freq = (self.square1.freq & 0x700) | u16::from(value),
            0x65 => {
                self.square1.freq = (self.square1.freq & 0xFF) | u16::from(value & 7) << 8;
                self.square1.length.enabled = value & 0x40 != 0;
                if value & 0x80 != 0 {
                    self.square1.trigger(true);
                }
            }
            0x68 => {
                self.square2.length.counter = length(value & 0x3F, 64);
                self.square2.duty = value >> 6;
            }
            0x69 => {
                self.square2.envelope.write(value);
                self.square2.on &= self.square2.envelope.dac_on();
            }
            0x6C => self.square2.freq = (self.square2.freq & 0x700) | u16::from(value),
            0x6D => {
                self.square2.freq = (self.square2.freq & 0xFF) | u16::from(value & 7) << 8;
                self.square2.length.enabled = value & 0x40 != 0;
                if value & 0x80 != 0 {
                    self.square2.trigger(false);
                }
            }
            0x70 => {
                self.wave.two_banks = value & 0x20 != 0;
                self.wave.bank = usize::from((value >> 6) & 1);
                self.wave.dac = value & 0x80 != 0;
                self.wave.on &= self.wave.dac;
            }
            0x72 => self.wave.length.counter = length(value, 256),
            0x73 => {
                self.wave.volume = (value >> 5) & 3;
                self.wave.force_75 = value & 0x80 != 0;
            }
            0x74 => self.wave.freq = (self.wave.freq & 0x700) | u16::from(value),
            0x75 => {
                self.wave.freq = (self.wave.freq & 0xFF) | u16::from(value & 7) << 8;
                self.wave.length.enabled = value & 0x40 != 0;
                if value & 0x80 != 0 {
                    self.wave.trigger();
                }
            }
            0x78 => self.noise.length.counter = length(value & 0x3F, 64),
            0x79 => {
                self.noise.envelope.write(value);
                self.noise.on &= self.noise.envelope.dac_on();
            }
            0x7C => {
                self.noise.ratio = value & 7;
                self.noise.short = value & 8 != 0;
                self.noise.shift = value >> 4;
            }
            0x7D => {
                self.noise.length.enabled = value & 0x40 != 0;
                if value & 0x80 != 0 {
                    self.noise.trigger();
                }
            }
            0x83 => {
                // FIFO resets: act, and don't stay set.
                if value & 0x08 != 0 {
                    self.fifo[0].reset();
                }
                if value & 0x80 != 0 {
                    self.fifo[1].reset();
                }
                self.regs[offset - FIRST_REG] &= !0x88;
            }
            _ => {}
        }
    }

    /// The master switch goes off: the Game Boy channels stop and their
    /// registers clear.
    fn power_off(&mut self) {
        let ram = self.wave.ram;
        self.square1 = Square::default();
        self.square2 = Square::default();
        self.wave = Wave::default();
        self.wave.ram = ram; // wave RAM survives
        self.noise = Noise::default();
        self.regs[..REG_SOUNDCNT_H - FIRST_REG].fill(0);
    }
}
