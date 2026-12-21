//! Turns the mix into samples for the sound card, without the grit that
//! comes from just reading it 48,000 times a second.
//!
//! The mix is a staircase: it holds a level until a channel or a Direct
//! Sound queue moves on, at any CPU cycle. Reading it at the host's rate
//! rounds every stair to the nearest sample. A 13,379 Hz music sample then
//! lasts 3 output samples, sometimes 4, and tones too high for the host's
//! rate fold back as wrong, lower ones (aliasing).
//!
//! Instead, every change of level is given its exact time, and added as a
//! step that has no frequencies above what the host's rate can carry (a
//! "band-limited step"). A step is the running sum of a short pulse, so
//! [`Output::step`] adds a pulse to a ring buffer and [`Output::emit`] adds
//! the buffer up, one sample at a time.
//!
//! It is all whole numbers and each pulse adds up to exactly [`ONE`], so the
//! level can't drift, however long a game runs. The sound comes
//! `TAPS / 2 + 1` samples (about a third of a millisecond) later.

use crate::CPU_HZ;
use crate::scheduler::Cycle;
use std::sync::OnceLock;

/// The length of a pulse, in output samples.
const TAPS: usize = 32;
/// How finely a step's time is kept: this many places between two samples.
const PHASES: usize = 512;
/// What a pulse adds up to.
const ONE: i32 = 1 << 14;
/// The ring buffer's length: a power of two, with room for a whole pulse
/// plus steps that come a little early.
const RING: usize = 64;
/// Where the pulse stops passing sound, as a part of the output rate (0.5 is
/// the most a rate can carry).
const CUTOFF: f64 = 0.44;
/// The shape of the pulse's window: higher blocks more, but less sharply.
const KAISER_BETA: f64 = 6.0;

type Kernel = [[i16; TAPS]; PHASES];

/// The pulse at each phase: a windowed sinc, made once.
fn kernel() -> &'static Kernel {
    static KERNEL: OnceLock<Box<Kernel>> = OnceLock::new();
    KERNEL.get_or_init(|| {
        let mut table = Box::new([[0; TAPS]; PHASES]);
        for (phase, row) in table.iter_mut().enumerate() {
            let centre = (TAPS / 2 - 1) as f64 + phase as f64 / PHASES as f64;
            let taps: [f64; TAPS] = std::array::from_fn(|k| {
                let x = k as f64 - centre;
                let edge = x / (TAPS / 2) as f64;
                sinc(2.0 * CUTOFF * x)
                    * bessel_i0(KAISER_BETA * (1.0 - edge * edge).max(0.0).sqrt())
            });
            let total: f64 = taps.iter().sum();
            for (out, tap) in row.iter_mut().zip(taps) {
                *out = (tap / total * f64::from(ONE)).round() as i16;
            }
            // Rounding may leave the sum a little off: put the rest in the
            // middle, where it is smallest by comparison.
            let sum: i32 = row.iter().map(|&t| i32::from(t)).sum();
            row[TAPS / 2 - 1 + phase / (PHASES / 2)] += (ONE - sum) as i16;
        }
        table
    })
}

fn sinc(x: f64) -> f64 {
    let x = x * std::f64::consts::PI;
    if x == 0.0 { 1.0 } else { x.sin() / x }
}

/// The modified Bessel function I₀, which the Kaiser window is made of.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for n in 1..30 {
        term *= (x / (2.0 * f64::from(n))).powi(2);
        sum += term;
    }
    sum
}

/// The sound on its way to the host.
pub struct Output {
    /// Output samples per second.
    pub rate: u32,
    /// Sample `n` is due at `base + n × CPU_HZ / rate`: exact, so the rate
    /// never drifts.
    base: Cycle,
    /// Samples made so far.
    count: u64,
    /// The mix's level now (left, right).
    level: [i32; 2],
    /// Pulses not yet added up. Sample `n` (from 0) takes slot `n % RING`.
    ring: [[i32; 2]; RING],
    sum: [i32; 2],
}

impl Output {
    pub fn new(rate: u32, now: Cycle) -> Self {
        Self {
            rate,
            base: now,
            count: 0,
            level: [0; 2],
            ring: [[0; 2]; RING],
            sum: [0; 2],
        }
    }

    /// When the next sample is due.
    pub fn next_at(&self) -> Cycle {
        self.base + (self.count + 1) * CPU_HZ / u64::from(self.rate)
    }

    /// The mix is at `level` (left, right; 512 is full) from cycle `at` on.
    pub fn step(&mut self, level: [i32; 2], at: Cycle) {
        if level == self.level {
            return;
        }
        let change = [level[0] - self.level[0], level[1] - self.level[1]];
        self.level = level;

        // The time in samples, and which phase between two of them.
        let cycles = u128::from(at.saturating_sub(self.base));
        let time = (cycles * u128::from(self.rate) * PHASES as u128 / u128::from(CPU_HZ)) as u64;
        let (sample, phase) = (time / PHASES as u64, (time % PHASES as u64) as usize);
        // Alarms can fire a little late and long instructions run ahead:
        // keep to the part of the ring that is free.
        let sample = sample.clamp(
            self.count.saturating_sub(1),
            self.count + (RING - TAPS - 1) as u64,
        );
        for (k, &tap) in kernel()[phase].iter().enumerate() {
            let slot = &mut self.ring[(sample as usize + 1 + k) % RING];
            slot[0] += change[0] * i32::from(tap);
            slot[1] += change[1] * i32::from(tap);
        }
    }

    /// Makes the sample that is due (left, right).
    pub fn emit(&mut self) -> [f32; 2] {
        let pulses = std::mem::take(&mut self.ring[self.count as usize % RING]);
        self.count += 1;
        self.sum[0] += pulses[0];
        self.sum[1] += pulses[1];
        // Near full volume a smoothed step can pass it slightly.
        self.sum
            .map(|s| (s as f32 / (512 * ONE) as f32).clamp(-1.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pulse_adds_up_to_exactly_one() {
        for (phase, row) in kernel().iter().enumerate() {
            let sum: i32 = row.iter().map(|&t| i32::from(t)).sum();
            assert_eq!(sum, ONE, "phase {phase}");
        }
    }

    #[test]
    fn the_level_never_drifts() {
        let mut out = Output::new(48_000, 0);
        let mut at = 0;
        for n in 0..200_000u64 {
            at += 1 + n * 7919 % 900; // uneven, odd times
            while out.next_at() <= at {
                out.emit();
            }
            out.step([(n * 31 % 1023) as i32 - 511, 0], at);
        }
        out.step([256, -128], at);
        for _ in 1..RING {
            out.emit();
        }
        assert_eq!(out.emit(), [0.5, -0.25]);
    }

    #[test]
    fn a_step_lands_at_its_exact_time() {
        // The same step 0.4 of a sample later: the sum of all samples after
        // it is smaller by 0.4 of its height. Just reading the level at each
        // sample could only be off by a whole one.
        let total = |at: Cycle| -> f32 {
            let mut out = Output::new(48_000, 0);
            out.step([256, 0], at);
            (0..60).map(|_| out.emit()[0]).sum()
        };
        let sample = CPU_HZ as f64 / 48_000.0;
        let moved = total((4.0 * sample) as Cycle) - total((4.4 * sample) as Cycle);
        assert!((moved - 0.4 * 0.5).abs() < 0.003, "{moved}");
    }
}
