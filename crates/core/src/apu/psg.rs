//! The four Game Boy-style channels ("PSG"; GBATEK, "GBA Sound Channel 1–4").
//!
//! Each channel's waveform runs on its own timer, counted in CPU cycles.
//! Nothing ticks: [`super::Apu`] calls `advance(cycles)` with the time
//! passed whenever it needs a sample or the game changes a register.
//!
//! Outputs are signed, −15 to +15 at full volume: a square wave swings
//! between +volume and −volume, which keeps the mix centred.
//!
//! The 512 Hz frame sequencer ([`super::Apu::sequencer_step`]) clocks the
//! slow parts: length timers at 256 Hz, the sweep at 128 Hz, envelopes at
//! 64 Hz.

use serde::{Deserialize, Serialize};

/// The four square-wave duty cycles, one bit per eighth of the wave.
const DUTY: [[bool; 8]; 4] = [
    [false, false, false, false, false, false, false, true], // 12.5%
    [true, false, false, false, false, false, false, true],  // 25%
    [true, false, false, false, false, true, true, true],    // 50%
    [false, true, true, true, true, true, true, false],      // 75%
];

/// A volume envelope: starts at `initial` and moves by 1 every `period`
/// 64 Hz steps, up or down, stopping at 0 or 15. Register byte: bits 0–2
/// period (0 = hold), bit 3 up, bits 4–7 initial volume.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Envelope {
    initial: u8,
    up: bool,
    period: u8,
    timer: u8,
    pub volume: u8,
}

impl Envelope {
    pub fn write(&mut self, byte: u8) {
        self.period = byte & 7;
        self.up = byte & 8 != 0;
        self.initial = byte >> 4;
    }

    /// Whether the channel's output stage is on: an envelope that starts
    /// silent and only falls switches the channel off.
    pub fn dac_on(&self) -> bool {
        self.initial != 0 || self.up
    }

    fn trigger(&mut self) {
        self.volume = self.initial;
        self.timer = self.period;
    }

    fn clock(&mut self) {
        if self.period == 0 {
            return;
        }
        self.timer = self.timer.saturating_sub(1);
        if self.timer == 0 {
            self.timer = self.period;
            if self.up && self.volume < 15 {
                self.volume += 1;
            } else if !self.up && self.volume > 0 {
                self.volume -= 1;
            }
        }
    }
}

/// A length timer: when enabled, switches the channel off after `counter`
/// 256 Hz steps.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Length {
    pub counter: u16,
    pub enabled: bool,
}

impl Length {
    /// Clocks the timer; returns whether it just ran out.
    fn clock(&mut self) -> bool {
        if self.enabled && self.counter > 0 {
            self.counter -= 1;
            return self.counter == 0;
        }
        false
    }

    fn trigger(&mut self, full: u16) {
        if self.counter == 0 {
            self.counter = full;
        }
    }
}

/// Counts whole steps of `period` cycles; keeps the remainder.
fn steps(acc: &mut u64, cycles: u64, period: u64) -> u64 {
    *acc += cycles;
    let n = *acc / period;
    *acc %= period;
    n
}

/// Cycles until the next step, at least 1 (a period the game just made
/// shorter may already be over).
fn until_step(acc: u64, period: u64) -> u64 {
    period.saturating_sub(acc).max(1)
}

/// Channels 1 and 2. Channel 1 also has the frequency sweep.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Square {
    pub on: bool,
    pub duty: u8,
    /// 11-bit frequency value: one eighth of the wave lasts
    /// 16 × (2048 − freq) cycles, so the tone is 131072 / (2048 − freq) Hz.
    pub freq: u16,
    position: u8,
    acc: u64,
    pub envelope: Envelope,
    pub length: Length,
    pub sweep: Sweep,
}

/// Channel 1's frequency sweep (`SOUND1CNT_L`): every `period` 128 Hz
/// steps, the frequency moves by itself shifted right by `shift`.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Sweep {
    pub period: u8,
    pub down: bool,
    pub shift: u8,
    timer: u8,
    enabled: bool,
    shadow: u16,
}

impl Sweep {
    pub fn write(&mut self, byte: u8) {
        self.shift = byte & 7;
        self.down = byte & 8 != 0;
        self.period = (byte >> 4) & 7;
    }

    fn next_freq(&self) -> u16 {
        let delta = self.shadow >> self.shift;
        if self.down {
            self.shadow - delta
        } else {
            self.shadow + delta
        }
    }

    fn reload_timer(&mut self) {
        self.timer = if self.period == 0 { 8 } else { self.period };
    }
}

impl Square {
    pub fn trigger(&mut self, with_sweep: bool) {
        self.on = self.envelope.dac_on();
        self.length.trigger(64);
        self.envelope.trigger();
        self.acc = 0;
        if with_sweep {
            let s = &mut self.sweep;
            s.shadow = self.freq;
            s.reload_timer();
            s.enabled = s.period != 0 || s.shift != 0;
            if s.shift != 0 && s.next_freq() > 2047 {
                self.on = false;
            }
        }
    }

    fn period(&self) -> u64 {
        16 * (2048 - u64::from(self.freq))
    }

    /// Cycles until the waveform's next step (never, while it's off).
    pub fn next_step(&self) -> u64 {
        if self.on {
            until_step(self.acc, self.period())
        } else {
            u64::MAX
        }
    }

    pub fn advance(&mut self, cycles: u64) {
        if self.on {
            let period = self.period();
            let n = steps(&mut self.acc, cycles, period);
            self.position = ((u64::from(self.position) + n) % 8) as u8;
        }
    }

    pub fn output(&self) -> i32 {
        if !self.on {
            return 0;
        }
        let volume = i32::from(self.envelope.volume);
        if DUTY[usize::from(self.duty)][usize::from(self.position)] {
            volume
        } else {
            -volume
        }
    }

    pub fn clock_length(&mut self) {
        if self.length.clock() {
            self.on = false;
        }
    }

    pub fn clock_envelope(&mut self) {
        self.envelope.clock();
    }

    pub fn clock_sweep(&mut self) {
        let s = &mut self.sweep;
        s.timer = s.timer.saturating_sub(1);
        if s.timer != 0 {
            return;
        }
        s.reload_timer();
        if !s.enabled || s.period == 0 {
            return;
        }
        let next = s.next_freq();
        if next > 2047 {
            self.on = false;
        } else if s.shift != 0 {
            s.shadow = next;
            self.freq = next;
            if s.next_freq() > 2047 {
                self.on = false;
            }
        }
    }
}

/// Channel 3: plays 4-bit samples from wave RAM. Two 16-byte banks; the
/// game writes the bank that isn't playing.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Wave {
    pub on: bool,
    /// `SOUND3CNT_L` bit 7: the channel's output stage.
    pub dac: bool,
    /// Play both banks as one 64-sample wave (bit 5)...
    pub two_banks: bool,
    /// ...starting from this bank, which is also the one playing (bit 6).
    pub bank: usize,
    /// 0 silent, 1 100%, 2 50%, 3 25%.
    pub volume: u8,
    pub force_75: bool,
    /// One sample lasts 8 × (2048 − freq) cycles.
    pub freq: u16,
    position: usize,
    acc: u64,
    pub ram: [u8; 32],
    pub length: Length,
}

impl Wave {
    pub fn trigger(&mut self) {
        self.on = self.dac;
        self.length.trigger(256);
        self.position = 0;
        self.acc = 0;
    }

    fn samples(&self) -> usize {
        if self.two_banks { 64 } else { 32 }
    }

    fn period(&self) -> u64 {
        8 * (2048 - u64::from(self.freq))
    }

    /// Cycles until the waveform's next step (never, while it's off).
    pub fn next_step(&self) -> u64 {
        if self.on {
            until_step(self.acc, self.period())
        } else {
            u64::MAX
        }
    }

    pub fn advance(&mut self, cycles: u64) {
        if self.on {
            let period = self.period();
            let n = steps(&mut self.acc, cycles, period);
            self.position = (self.position + (n % 64) as usize) % self.samples();
        }
    }

    pub fn output(&self) -> i32 {
        if !self.on {
            return 0;
        }
        let index = (self.bank * 32 + self.position) % 64;
        let byte = self.ram[index / 2];
        let nibble = if index.is_multiple_of(2) {
            byte >> 4
        } else {
            byte & 0xF
        };
        let sample = i32::from(nibble) * 2 - 15;
        if self.force_75 {
            sample * 3 / 4
        } else {
            match self.volume {
                1 => sample,
                2 => sample / 2,
                3 => sample / 4,
                _ => 0,
            }
        }
    }

    pub fn clock_length(&mut self) {
        if self.length.clock() {
            self.on = false;
        }
    }
}

/// Channel 4: noise from a linear-feedback shift register.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Noise {
    pub on: bool,
    /// 7-bit mode (a buzzier, repeating noise) instead of 15-bit.
    pub short: bool,
    /// Dividing ratio `r` and shift `s` (`SOUND4CNT_H`): the register shifts
    /// 524288 / r / 2^(s+1) times a second, with r = 0 counting as 0.5.
    pub ratio: u8,
    pub shift: u8,
    pub(super) lfsr: u16,
    acc: u64,
    pub envelope: Envelope,
    pub length: Length,
}

impl Noise {
    pub fn trigger(&mut self) {
        self.on = self.envelope.dac_on();
        self.length.trigger(64);
        self.envelope.trigger();
        self.lfsr = if self.short { 0x7F } else { 0x7FFF };
        self.acc = 0;
    }

    fn period(&self) -> u64 {
        let base = if self.ratio == 0 {
            16
        } else {
            32 * u64::from(self.ratio)
        };
        base << (self.shift + 1)
    }

    /// Cycles until the register's next shift (never, while it's off).
    pub fn next_step(&self) -> u64 {
        if self.on {
            until_step(self.acc, self.period())
        } else {
            u64::MAX
        }
    }

    pub fn advance(&mut self, cycles: u64) {
        if !self.on {
            return;
        }
        // The sequence repeats after 2^15 − 1 shifts, so there's no point
        // doing more than that after a long gap.
        let period = self.period();
        let n = steps(&mut self.acc, cycles, period).min(0x7FFF);
        for _ in 0..n {
            let bit = (self.lfsr ^ (self.lfsr >> 1)) & 1;
            self.lfsr = (self.lfsr >> 1) | (bit << 14);
            if self.short {
                self.lfsr = (self.lfsr & !0x40) | (bit << 6);
            }
        }
    }

    pub fn output(&self) -> i32 {
        if !self.on {
            return 0;
        }
        let volume = i32::from(self.envelope.volume);
        if self.lfsr & 1 == 0 { volume } else { -volume }
    }

    pub fn clock_length(&mut self) {
        if self.length.clock() {
            self.on = false;
        }
    }

    pub fn clock_envelope(&mut self) {
        self.envelope.clock();
    }
}
