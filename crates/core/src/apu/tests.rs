//! Sound tests: each channel's pitch and shape, the slow controls, Direct
//! Sound, mixing, and the output rate.

use super::*;
use std::f64::consts::TAU;

const MASTER_ON: u8 = 0x80;

/// An APU with the master switch on, everything routed to both sides at
/// full volume.
fn apu() -> Apu {
    let mut a = Apu::new();
    a.write8(REG_SOUNDCNT_X, MASTER_ON, 0);
    a.write8(REG_SOUNDCNT_L, 0x77, 0); // master volume 7 both sides
    a.write8(REG_SOUNDCNT_L + 1, 0xFF, 0); // all four channels both sides
    a.write8(REG_SOUNDCNT_H, 0x02, 0); // Game Boy channels at 100%
    a
}

fn write16(a: &mut Apu, offset: usize, value: u16, now: Cycle) {
    a.write8(offset, value as u8, now);
    a.write8(offset + 1, (value >> 8) as u8, now);
}

/// Cycles between the sign changes of `output` over `span` cycles, in
/// steps of `step` cycles.
fn edges(a: &mut Apu, output: impl Fn(&Apu) -> i32, span: u64, step: u64) -> Vec<u64> {
    let mut found = Vec::new();
    let mut last = output(a);
    let start = a.last;
    for t in (start..start + span).step_by(step as usize) {
        a.catch_up(t);
        let now = output(a);
        if now.signum() != last.signum() {
            found.push(t);
        }
        last = now;
    }
    found
}

// ── Square channels ───────────────────────────────────────────────────────

#[test]
fn square_pitch_follows_the_frequency_register() {
    let mut a = apu();
    // freq 1024: one eighth of the wave every 16 × 1024 cycles, so a 50%
    // duty wave flips every 4 eighths = 65536 cycles (256 Hz).
    a.write8(0x68, 2 << 6, 0); // SOUND2CNT_L: duty 50%
    a.write8(0x69, 0xF0, 0); // volume 15, no envelope
    write16(&mut a, 0x6C, 1024 | 0x8000, 0); // SOUND2CNT_H: freq, restart
    let flips = edges(&mut a, |a| a.square2.output(), 4 * 65536, 256);
    let gaps: Vec<u64> = flips.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        gaps.len() >= 2 && gaps.iter().all(|&g| g == 65536),
        "{gaps:?}"
    );
    assert_eq!(a.square2.output().abs(), 15);
}

#[test]
fn square_duty_cycles() {
    for (duty, high) in [(0, 1), (1, 2), (2, 4), (3, 6)] {
        let mut a = apu();
        a.write8(0x68, duty << 6, 0);
        a.write8(0x69, 0xF0, 0);
        write16(&mut a, 0x6C, 2047 | 0x8000, 0); // one eighth = 16 cycles
        let mut highs = 0;
        for t in 0..8 {
            a.catch_up(t * 16 + 8);
            highs += usize::from(a.square2.output() > 0);
        }
        assert_eq!(highs, high, "duty {duty}");
    }
}

#[test]
fn envelope_steps_at_64_hz() {
    let mut a = apu();
    a.write8(0x69, 0xF1, 0); // volume 15, down, every 1/64 s
    write16(&mut a, 0x6C, 0x8000, 0);
    for step in 0..8 * 3 {
        a.sequencer_step(step * SEQUENCER_CYCLES);
    }
    assert_eq!(a.square2.envelope.volume, 12, "three 64 Hz steps");
}

#[test]
fn length_cuts_the_channel_off() {
    let mut a = apu();
    a.write8(0x68, 62, 0); // length 64 − 62 = 2 steps of 256 Hz
    a.write8(0x69, 0xF0, 0);
    write16(&mut a, 0x6C, 0x4000 | 0x8000, 0); // length on, restart
    assert!(a.square2.on);
    for step in 0..3 {
        a.sequencer_step(step * SEQUENCER_CYCLES); // steps 0 and 2 clock length
    }
    assert!(!a.square2.on);
    assert_eq!(a.read8(REG_SOUNDCNT_X) & 2, 0, "its playing flag is off");
}

#[test]
fn a_silent_falling_envelope_switches_the_channel_off() {
    let mut a = apu();
    a.write8(0x69, 0x00, 0); // volume 0, down: the output stage is off
    write16(&mut a, 0x6C, 0x8000, 0);
    assert!(!a.square2.on);
}

#[test]
fn sweep_raises_channel_1() {
    let mut a = apu();
    a.write8(0x60, 1 << 4 | 1, 0); // every 128 Hz step, up by freq >> 1
    a.write8(0x63, 0xF0, 0);
    write16(&mut a, 0x64, 256 | 0x8000, 0);
    for step in 0..3 {
        a.sequencer_step(step * SEQUENCER_CYCLES); // step 2 clocks the sweep
    }
    assert_eq!(a.square1.freq, 384);
    // Up until it would pass 2047: then the channel stops.
    for step in 3..64 {
        a.sequencer_step(step * SEQUENCER_CYCLES);
    }
    assert!(!a.square1.on);
}

// ── Wave channel ──────────────────────────────────────────────────────────

#[test]
fn wave_plays_its_ram_from_the_playing_bank() {
    let mut a = apu();
    // The CPU writes the bank that isn't playing: bank 1 while bank 0 plays.
    a.write8(0x70, 0x00, 0);
    a.write8(WAVE_RAM, 0xF0, 0); // samples 15, 0
    assert_eq!(a.wave.ram[16], 0xF0, "written to bank 1");
    // Play bank 1, full volume, one sample per 8 × 1 cycles (freq 2047).
    a.write8(0x70, 0x80 | 0x40, 0);
    a.write8(0x73, 1 << 5, 0);
    write16(&mut a, 0x74, 2047 | 0x8000, 0);
    assert_eq!(a.wave.output(), 15);
    a.catch_up(8);
    assert_eq!(a.wave.output(), -15);
    assert_eq!(a.read8(WAVE_RAM), 0, "the CPU now sees bank 0");
}

#[test]
fn wave_volume_settings() {
    let mut a = apu();
    a.write8(WAVE_RAM, 0xF0, 0);
    a.write8(0x70, 0x80 | 0x40, 0);
    write16(&mut a, 0x74, 0x8000, 0);
    for (setting, out) in [(0, 0), (1 << 5, 15), (2 << 5, 7), (3 << 5, 3), (0x80, 11)] {
        a.write8(0x73, setting, 0);
        assert_eq!(a.wave.output(), out, "setting {setting:#X}");
    }
}

// ── Noise channel ─────────────────────────────────────────────────────────

/// How long the noise sequence takes to repeat, in shifts.
fn noise_period(short: bool) -> usize {
    let mut a = apu();
    a.write8(0x79, 0xF0, 0);
    a.write8(0x7C, if short { 8 } else { 0 }, 0); // r = 0, s = 0: a shift every 32 cycles
    write16(&mut a, 0x7C, if short { 8 } else { 0 } | 0x8000, 0);
    let start = a.noise.lfsr;
    let mask = if short { 0x7F } else { 0x7FFF };
    for n in 1..=40_000 {
        a.catch_up(n as u64 * 32);
        if a.noise.lfsr & mask == start & mask {
            return n;
        }
    }
    0
}

#[test]
fn noise_repeats_after_2_to_the_15_or_7_minus_1() {
    assert_eq!(noise_period(false), 32767);
    assert_eq!(noise_period(true), 127);
}

// ── Direct Sound ──────────────────────────────────────────────────────────

#[test]
fn fifo_plays_one_sample_per_timer_overflow_and_asks_for_refills() {
    let mut a = apu();
    // FIFO A follows timer 0, FIFO B timer 1.
    write16(&mut a, REG_SOUNDCNT_H, 0x0002 | 1 << 14, 0);
    for byte in 0..20u8 {
        a.write8(FIFO_A + usize::from(byte % 4), byte, 0);
    }
    assert_eq!(
        a.timer_overflow(1, 0),
        2,
        "only B follows timer 1, and it is empty: refill B"
    );
    assert_eq!(a.fifo[0].current, 0);
    assert_eq!(a.timer_overflow(0, 0), 0, "19 left: no refill yet");
    assert_eq!(a.fifo[0].current, 0, "first sample played");
    for _ in 0..2 {
        a.timer_overflow(0, 0);
    }
    assert_eq!(a.fifo[0].current, 2);
    assert_eq!(a.timer_overflow(0, 0), 1, "16 left: refill A");
}

#[test]
fn fifo_reset_empties_the_queue() {
    let mut a = apu();
    a.write8(FIFO_B, 0x55, 0);
    a.write8(REG_SOUNDCNT_H + 1, 0x80, 0); // reset B
    assert!(a.fifo[1].queue.is_empty());
    assert_eq!(
        a.read8(REG_SOUNDCNT_H + 1) & 0x80,
        0,
        "the reset bit doesn't stay"
    );
}

// ── Mixing ────────────────────────────────────────────────────────────────

#[test]
fn direct_sound_volume_and_sides() {
    let mut a = apu();
    a.fifo[0].current = 64;
    // FIFO A at 100%, left only: 64 × 4 = 256 of 512.
    write16(&mut a, REG_SOUNDCNT_H, 0x0002 | 1 << 2 | 1 << 9, 0);
    assert_eq!(a.mix(), [256, 0]);
    // At 50%: half that.
    write16(&mut a, REG_SOUNDCNT_H, 0x0002 | 1 << 9, 0);
    assert_eq!(a.mix(), [128, 0]);
}

#[test]
fn game_boy_channel_volume_ratio_and_routing() {
    let mut a = apu();
    a.write8(0x69, 0xF0, 0);
    write16(&mut a, 0x6C, 0x8000, 0);
    let level = a.square2.output(); // ±15
    a.write8(REG_SOUNDCNT_L + 1, 0x02, 0); // channel 2, right only
    assert_eq!(a.mix(), [0, level * 8]);
    write16(&mut a, REG_SOUNDCNT_H, 0x0000, 0); // 25%
    assert_eq!(a.mix()[1], level * 8 / 4);
}

#[test]
fn output_is_clamped_to_ten_bits() {
    let mut a = apu();
    a.fifo[0].current = 127;
    a.fifo[1].current = 127;
    write16(
        &mut a,
        REG_SOUNDCNT_H,
        0x0002 | 3 << 2 | 3 << 8 | 3 << 12,
        0,
    );
    assert_eq!(a.mix()[0], 0x3FF - 0x200);
}

#[test]
fn master_switch_off_silences_and_clears() {
    let mut a = apu();
    a.write8(0x69, 0xF0, 0);
    write16(&mut a, 0x6C, 0x8000, 0);
    a.write8(REG_SOUNDCNT_X, 0, 0);
    assert_eq!(a.mix(), [0, 0]);
    assert!(!a.square2.on);
    assert_eq!(a.read8(0x69), 0, "registers cleared");
    a.write8(0x69, 0xF0, 0);
    assert_eq!(a.read8(0x69), 0, "and locked while off");
}

#[test]
fn write_only_bits_read_as_zero() {
    let mut a = apu();
    a.write8(0x62, 0xFF, 0); // length (write-only) and duty
    assert_eq!(a.read8(0x62), 0xC0);
    write16(&mut a, 0x6C, 0x47FF, 0); // frequency is write-only
    assert_eq!(a.read8(0x6C), 0);
    assert_eq!(a.read8(0x6D), 0x40);
}

// ── Output rate ───────────────────────────────────────────────────────────

#[test]
fn one_second_makes_exactly_rate_samples() {
    for rate in [48_000, 44_100, 32_768] {
        let mut a = apu();
        let mut s = Scheduler::new();
        a.set_sample_rate(rate, &mut s);
        s.advance_by(CPU_HZ);
        while let Some((Event::AudioSample, due)) = s.pop_due() {
            a.sample(due, &mut s);
        }
        assert_eq!(a.samples_ready(), rate as usize, "{rate} Hz");
    }
}

/// How strong the tone `hz` is in the left channel of `samples`.
fn tone(samples: &[f32], rate: f64, hz: f64) -> f64 {
    let n = samples.len() / 2;
    let (mut re, mut im) = (0.0, 0.0);
    for i in 0..n {
        let t = i as f64 / n as f64;
        let window = 0.42 - 0.5 * (TAU * t).cos() + 0.08 * (2.0 * TAU * t).cos();
        let angle = TAU * hz * i as f64 / rate;
        re += f64::from(samples[2 * i]) * window * angle.cos();
        im += f64::from(samples[2 * i]) * window * angle.sin();
    }
    re.hypot(im)
}

#[test]
fn high_tones_do_not_fold_back_as_wrong_ones() {
    let mut a = apu();
    let mut s = Scheduler::new();
    a.set_sample_rate(48_000, &mut s);
    a.write8(0x68, 2 << 6, 0); // duty 50%
    a.write8(0x69, 0xF0, 0);
    write16(&mut a, 0x6C, (2048 - 18) | 0x8000, 0); // 131072 / 18 = 7282 Hz
    s.advance_by(CPU_HZ / 4);
    while let Some((Event::AudioSample, due)) = s.pop_due() {
        a.sample(due, &mut s);
    }
    let out: Vec<f32> = a.drain().collect();
    let hz = 131_072.0 / 18.0;
    let level = |f: f64| 20.0 * (tone(&out, 48_000.0, f) / tone(&out, 48_000.0, hz)).log10();
    // The wave's 5th and 7th harmonics are above 24 kHz. Read naively they
    // come back as 11.6 and 3 kHz, at -14 and -17 dB.
    for harmonic in [5.0, 7.0] {
        let wrong = (48_000.0 - harmonic * hz).abs();
        assert!(
            level(wrong) < -55.0,
            "{wrong:.0} Hz: {:.1} dB",
            level(wrong)
        );
    }
}

#[test]
fn sound_on_or_off_runs_the_channels_the_same() {
    let run = |rate: u32| {
        let mut a = apu();
        let mut s = Scheduler::new();
        a.set_sample_rate(rate, &mut s);
        a.write8(0x69, 0xF0, 0);
        write16(&mut a, 0x6C, 1999 | 0x8000, 0);
        a.write8(0x79, 0xF0, 0);
        write16(&mut a, 0x7C, 0x8012, 0);
        for t in [100, 4_321, 50_000, 222_222] {
            a.catch_up(t);
        }
        (a.square2.output(), a.noise.lfsr)
    };
    assert_eq!(run(0), run(48_000));
}
