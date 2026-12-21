//! One or more tests per BIOS function: each sets up registers and memory,
//! calls the function as an SWI would, and checks the result.

use super::*;
use crate::cartridge::{Cartridge, test_rom};

const EWRAM: u32 = 0x0200_0000;
const SRC: u32 = EWRAM;
const DST: u32 = EWRAM + 0x1000;

fn machine() -> (Cpu, Bus) {
    let mut bus = Bus::new(Cartridge::new(test_rom(0x400)).unwrap());
    let cpu = Cpu::new_skip_bios(&mut bus);
    (cpu, bus)
}

/// Calls BIOS function `n` with r0–r3 set.
fn call(cpu: &mut Cpu, bus: &mut Bus, n: u32, args: [u32; 4]) {
    cpu.regs[..4].copy_from_slice(&args);
    cpu.software_interrupt(bus, n);
}

fn put(bus: &mut Bus, addr: u32, bytes: &[u8]) {
    for (i, &b) in bytes.iter().enumerate() {
        bus.write8(addr + i as u32, b, Seq);
    }
}

fn get(bus: &Bus, addr: u32, len: usize) -> Vec<u8> {
    (0..len).map(|i| bus.peek8(addr + i as u32)).collect()
}

// ── Time ──────────────────────────────────────────────────────────────────

#[test]
fn a_long_function_leaves_its_time_for_interrupts() {
    let (mut cpu, mut bus) = machine();
    let start = bus.now();
    call(&mut cpu, &mut bus, 0x0C, [SRC, DST, 0x400, 0]); // CpuFastSet, 1024 words
    // The copy is done, but its time is still to pass: an interrupt can
    // come in meanwhile.
    assert_eq!(bus.now(), start + u64::from(CALL_CYCLES));
    assert!(cpu.bios_until.is_some_and(|until| until > bus.now() + LONG));
    // A short one just takes its time.
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x06, [7, 2, 0, 0]);
    assert_eq!(cpu.bios_until, None);
}

// ── Maths ─────────────────────────────────────────────────────────────────

#[test]
fn div_returns_quotient_remainder_and_absolute_quotient() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x06, [7, 2, 0, 0]);
    assert_eq!((cpu.regs[0], cpu.regs[1], cpu.regs[3]), (3, 1, 3));
    call(&mut cpu, &mut bus, 0x06, [-7i32 as u32, 2, 0, 0]);
    assert_eq!(
        (cpu.regs[0] as i32, cpu.regs[1] as i32, cpu.regs[3]),
        (-3, -1, 3)
    );
}

#[test]
fn div_arm_swaps_the_arguments() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x07, [2, 7, 0, 0]);
    assert_eq!((cpu.regs[0], cpu.regs[1]), (3, 1));
}

#[test]
fn div_by_zero_does_not_stop_the_game() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x06, [5, 0, 0, 0]);
    assert_eq!((cpu.regs[0], cpu.regs[1], cpu.regs[3]), (1, 5, 1));
}

#[test]
fn sqrt_rounds_down() {
    let (mut cpu, mut bus) = machine();
    for (n, root) in [(0, 0), (16, 4), (17, 4), (u32::MAX, 0xFFFF)] {
        call(&mut cpu, &mut bus, 0x08, [n, 0, 0, 0]);
        assert_eq!(cpu.regs[0], root, "sqrt({n})");
    }
}

#[test]
fn arctan_of_one_is_45_degrees() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x09, [0, 0, 0, 0]);
    assert_eq!(cpu.regs[0], 0);
    call(&mut cpu, &mut bus, 0x09, [0x4000, 0, 0, 0]); // tan = 1.0
    let angle = cpu.regs[0] as i32;
    assert!(
        (0x1FF0..=0x2010).contains(&angle),
        "45° is 0x2000, got {angle:#x}"
    );
}

#[test]
fn arctan2_covers_every_quadrant() {
    assert_eq!(arctan2(1, 0), 0);
    assert_eq!(arctan2(0, 1), 0x4000);
    assert_eq!(arctan2(-1, 0), 0x8000);
    assert_eq!(arctan2(0, -1), 0xC000);
    for (x, y, expected) in [
        (100, 100, 0x2000),
        (-100, 100, 0x6000),
        (-100, -100, 0xA000),
        (100, -100, 0xE000),
    ] {
        let angle = arctan2(x, y);
        assert!(
            (angle - expected).abs() <= 0x10,
            "({x}, {y}): expected ~{expected:#x}, got {angle:#x}"
        );
    }
    // Through the SWI, x and y are 16-bit signed.
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x0A, [0xFFFF, 0, 0, 0]); // x = -1
    assert_eq!(cpu.regs[0], 0x8000);
}

#[test]
fn checksum_is_the_real_bios_value() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x0D, [0; 4]);
    assert_eq!(cpu.regs[0], 0xBAAE_187F);
}

// ── Affine ────────────────────────────────────────────────────────────────

fn halfwords(bus: &Bus, addr: u32, count: u32, stride: u32) -> Vec<i16> {
    (0..count)
        .map(|i| bus.peek16(addr + i * stride) as i16)
        .collect()
}

#[test]
fn obj_affine_set_identity_and_quarter_turn() {
    let (mut cpu, mut bus) = machine();
    // Two entries: scale 1.0 at angle 0, and scale 1.0 at 90° (0x4000).
    put(&mut bus, SRC, &[0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0, 0]);
    put(
        &mut bus,
        SRC + 8,
        &[0x00, 0x01, 0x00, 0x01, 0x00, 0x40, 0, 0],
    );
    call(&mut cpu, &mut bus, 0x0F, [SRC, DST, 2, 2]);
    assert_eq!(halfwords(&bus, DST, 4, 2), [0x100, 0, 0, 0x100]);
    assert_eq!(halfwords(&bus, DST + 8, 4, 2), [0, -0x100, 0x100, 0]);
}

#[test]
fn obj_affine_set_writes_with_a_stride_for_oam() {
    let (mut cpu, mut bus) = machine();
    put(&mut bus, SRC, &[0x00, 0x02, 0x00, 0x01, 0x00, 0x00, 0, 0]); // sx 2.0, sy 1.0
    call(&mut cpu, &mut bus, 0x0F, [SRC, DST, 1, 8]);
    assert_eq!(halfwords(&bus, DST, 4, 8), [0x200, 0, 0, 0x100]);
}

#[test]
fn bg_affine_set_moves_the_start_by_the_centre() {
    let (mut cpu, mut bus) = machine();
    // Origin (10.0, 20.0) in 19.8, centre (120, 80), scale 1.0, angle 0.
    let mut entry = Vec::new();
    entry.extend_from_slice(&(10u32 << 8).to_le_bytes());
    entry.extend_from_slice(&(20u32 << 8).to_le_bytes());
    entry.extend_from_slice(&120u16.to_le_bytes());
    entry.extend_from_slice(&80u16.to_le_bytes());
    entry.extend_from_slice(&0x100u16.to_le_bytes());
    entry.extend_from_slice(&0x100u16.to_le_bytes());
    entry.extend_from_slice(&[0, 0, 0, 0]);
    put(&mut bus, SRC, &entry);
    call(&mut cpu, &mut bus, 0x0E, [SRC, DST, 1, 0]);
    assert_eq!(halfwords(&bus, DST, 4, 2), [0x100, 0, 0, 0x100]);
    assert_eq!(bus.peek32(DST + 8) as i32, (10 - 120) << 8);
    assert_eq!(bus.peek32(DST + 12) as i32, (20 - 80) << 8);
}

// ── Copying ───────────────────────────────────────────────────────────────

#[test]
fn cpu_set_copies_and_fills_halfwords_and_words() {
    let (mut cpu, mut bus) = machine();
    put(&mut bus, SRC, &[1, 2, 3, 4, 5, 6, 7, 8]);
    call(&mut cpu, &mut bus, 0x0B, [SRC, DST, 3, 0]); // 3 halfwords
    assert_eq!(get(&bus, DST, 8), [1, 2, 3, 4, 5, 6, 0, 0]);

    call(&mut cpu, &mut bus, 0x0B, [SRC, DST, 4 | 1 << 24, 0]); // fill 4 halfwords
    assert_eq!(get(&bus, DST, 8), [1, 2, 1, 2, 1, 2, 1, 2]);

    call(
        &mut cpu,
        &mut bus,
        0x0B,
        [SRC + 4, DST, 2 | 1 << 24 | 1 << 26, 0],
    ); // fill 2 words
    assert_eq!(get(&bus, DST, 8), [5, 6, 7, 8, 5, 6, 7, 8]);
}

#[test]
fn cpu_fast_set_rounds_up_to_eight_words() {
    let (mut cpu, mut bus) = machine();
    put(&mut bus, SRC, &[0xAA; 4]);
    call(&mut cpu, &mut bus, 0x0C, [SRC, DST, 1 | 1 << 24, 0]); // asks for 1 word
    assert_eq!(
        bus.peek32(DST + 7 * 4),
        0xAAAA_AAAA,
        "a whole block of 8 is filled"
    );
    assert_eq!(bus.peek32(DST + 8 * 4), 0);
}

// ── Decompression ─────────────────────────────────────────────────────────

#[test]
fn bit_unpack_widens_with_an_offset() {
    let (mut cpu, mut bus) = machine();
    // 1 byte of 1-bit units → 4-bit units, offset 2 (not added to zeros).
    put(&mut bus, SRC, &[0b0000_0101]);
    let info = EWRAM + 0x800;
    put(&mut bus, info, &[1, 0, 1, 4, 2, 0, 0, 0]);
    call(&mut cpu, &mut bus, 0x10, [SRC, DST, info, 0]);
    // Units LSB first: 1,0,1,0,0,0,0,0 → 3,0,3,0,0,0,0,0 as nibbles.
    assert_eq!(bus.peek32(DST), 0x0000_0303);
}

#[test]
fn lz77_literals_and_a_back_reference() {
    let (mut cpu, mut bus) = machine();
    // "ABCABCABC": 3 literals, then copy 6 bytes from 3 back.
    put(
        &mut bus,
        SRC,
        &[0x10, 9, 0, 0, 0b0001_0000, b'A', b'B', b'C', 0x30, 0x02],
    );
    call(&mut cpu, &mut bus, 0x11, [SRC, DST, 0, 0]);
    assert_eq!(get(&bus, DST, 9), b"ABCABCABC");
}

#[test]
fn lz77_to_vram_writes_halfwords() {
    let (mut cpu, mut bus) = machine();
    put(&mut bus, SRC, &[0x10, 4, 0, 0, 0, 1, 2, 3, 4]);
    let vram = 0x0601_0000; // sprite VRAM ignores byte writes
    call(&mut cpu, &mut bus, 0x12, [SRC, vram, 0, 0]);
    assert_eq!(get(&bus, vram, 4), [1, 2, 3, 4]);
}

#[test]
fn run_length_runs_and_literals() {
    let (mut cpu, mut bus) = machine();
    // "AAAAAB": a run of 5 'A', then 1 literal 'B'.
    put(&mut bus, SRC, &[0x30, 6, 0, 0, 0x80 | 2, b'A', 0x00, b'B']);
    call(&mut cpu, &mut bus, 0x14, [SRC, DST, 0, 0]);
    assert_eq!(get(&bus, DST, 6), b"AAAAAB");
}

#[test]
fn huffman_with_a_two_leaf_tree() {
    let (mut cpu, mut bus) = machine();
    // 8-bit data, 4 bytes. Tree: size byte 1, root 0xC0 (both children are
    // data), leaves 'X' (bit 0) and 'Y' (bit 1). Bits 0110 → "XYYX".
    let mut data = vec![0x28, 4, 0, 0, 1, 0xC0, b'X', b'Y'];
    data.extend_from_slice(&0x6000_0000u32.to_le_bytes());
    put(&mut bus, SRC, &data);
    call(&mut cpu, &mut bus, 0x13, [SRC, DST, 0, 0]);
    assert_eq!(get(&bus, DST, 4), b"XYYX");
}

#[test]
fn diff_filters_add_up_differences() {
    let (mut cpu, mut bus) = machine();
    put(&mut bus, SRC, &[0x81, 4, 0, 0, 1, 1, 1, 1]);
    call(&mut cpu, &mut bus, 0x16, [SRC, DST, 0, 0]);
    assert_eq!(get(&bus, DST, 4), [1, 2, 3, 4]);

    put(&mut bus, SRC, &[0x82, 4, 0, 0, 0x00, 0x01, 0x01, 0x00]); // +0x100, +0x001
    call(&mut cpu, &mut bus, 0x18, [SRC, DST, 0, 0]);
    assert_eq!((bus.peek16(DST), bus.peek16(DST + 2)), (0x0100, 0x0101));
}

// ── System ────────────────────────────────────────────────────────────────

#[test]
fn register_ram_reset_clears_memory_but_keeps_the_stacks() {
    let (mut cpu, mut bus) = machine();
    bus.write32(EWRAM, 0x1234_5678, Seq);
    bus.write32(0x0300_0000, 0x1234_5678, Seq);
    bus.write32(0x0300_7FFC, 0x0800_0100, Seq); // the IRQ handler address
    call(&mut cpu, &mut bus, 0x01, [0x03, 0, 0, 0]); // EWRAM and IWRAM
    assert_eq!(bus.peek32(EWRAM), 0);
    assert_eq!(bus.peek32(0x0300_0000), 0);
    assert_eq!(bus.peek32(0x0300_7FFC), 0x0800_0100);
    assert_eq!(bus.peek16(0x0400_0000), 0x0080); // forced blank
}

#[test]
fn register_ram_reset_of_sound_keeps_silence_at_the_middle() {
    // LeafGreen resets the sound registers at start-up; a bias of 0 left
    // after that clipped off the lower half of every wave.
    let (mut cpu, mut bus) = machine();
    bus.write8(0x0400_0084, 0x80, Seq); // sound on
    bus.write16(0x0400_0080, 0x7777, Seq);
    call(&mut cpu, &mut bus, 0x01, [0x40, 0, 0, 0]);
    assert_eq!(bus.peek16(0x0400_0080), 0, "SOUNDCNT_L cleared");
    assert_eq!(
        bus.peek16(0x0400_0088) & 0x3FF,
        0x200,
        "SOUNDBIAS back at 0x200"
    );
}

#[test]
fn soft_reset_restarts_the_game() {
    let (mut cpu, mut bus) = machine();
    bus.write32(0x0300_7E00, 0xFFFF_FFFF, Seq);
    cpu.regs[13] = 0x1234;
    call(&mut cpu, &mut bus, 0x00, [0; 4]);
    assert_eq!(bus.peek32(0x0300_7E00), 0);
    let s = cpu.state();
    assert_eq!(s.regs[15], 0x0800_0000);
    assert_eq!(s.regs[13], 0x0300_7F00);
}

#[test]
fn halt_puts_the_cpu_to_sleep() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x02, [0; 4]);
    assert!(cpu.halted);
}

#[test]
fn unknown_functions_are_skipped() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x2A, [1, 2, 3, 4]);
    assert_eq!(&cpu.regs[..4], [1, 2, 3, 4]);
}

#[test]
fn sound_bias_sets_the_level() {
    let (mut cpu, mut bus) = machine();
    call(&mut cpu, &mut bus, 0x19, [1, 0, 0, 0]);
    assert_eq!(bus.peek16(0x0400_0088) & 0x3FF, 0x200);
    call(&mut cpu, &mut bus, 0x19, [0, 0, 0, 0]);
    assert_eq!(bus.peek16(0x0400_0088) & 0x3FF, 0);
}

#[test]
fn midi_key_to_freq_an_octave_doubles() {
    let (mut cpu, mut bus) = machine();
    bus.write32(SRC + 4, 0x10_0000, Seq); // sample's base frequency
    call(&mut cpu, &mut bus, 0x1F, [SRC, 168, 0, 0]);
    let low = cpu.regs[0];
    call(&mut cpu, &mut bus, 0x1F, [SRC, 180, 0, 0]);
    assert_eq!(cpu.regs[0], 0x10_0000); // key 180 = the base frequency
    assert_eq!(low, 0x08_0000); // 12 keys lower = half
}
