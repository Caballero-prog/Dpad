//! CPU unit tests: tricky instructions jsmolka's ROMs don't single out, and
//! the cycle costs the pipeline model produces (jsmolka doesn't test timing).
//!
//! Each test puts a few instructions at the start of a small test ROM and
//! steps the CPU through them. The ROM header starts at 0xA0, so the code must
//! stay below that.

use super::Cpu;
use crate::bus::Bus;
use crate::cartridge::{Cartridge, test_rom};

const ROM: u32 = 0x0800_0000;

fn machine(arm: &[u32], thumb: &[u16]) -> (Cpu, Bus) {
    let mut rom = test_rom(0x400);
    let mut at = 0;
    for word in arm {
        rom[at..at + 4].copy_from_slice(&word.to_le_bytes());
        at += 4;
    }
    for half in thumb {
        rom[at..at + 2].copy_from_slice(&half.to_le_bytes());
        at += 2;
    }
    assert!(at <= 0xA0, "test code runs into the header");
    let mut bus = Bus::new(Cartridge::new(rom).unwrap());
    let cpu = Cpu::new_skip_bios(&mut bus);
    (cpu, bus)
}

/// Runs Thumb code placed at ROM + 8, after a two-instruction ARM stub that
/// switches to Thumb (`add r0, pc, #1; bx r0`).
fn run_thumb(code: &[u16], steps: usize) -> (Cpu, Bus) {
    let (mut cpu, mut bus) = machine(&[0xE28F_0001, 0xE12F_FF10], code);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert!(cpu.thumb());
    for _ in 0..steps {
        cpu.step(&mut bus);
    }
    (cpu, bus)
}

// ── Thumb ─────────────────────────────────────────────────────────────────

#[test]
fn thumb_bl_is_two_halves() {
    // BL from ROM+0x08 to ROM+0x20: offset from PC (ROM+0x0C) is 0x14.
    let (cpu, _) = run_thumb(&[0xF000, 0xF80A], 1);
    // After the first half only LR holds the upper part of the target.
    assert_eq!(cpu.regs[14], ROM + 0x0C);
    let (cpu, _) = run_thumb(&[0xF000, 0xF80A], 2);
    let s = cpu.state();
    assert_eq!(s.regs[15], ROM + 0x20);
    // Return address: the instruction after the pair, with bit 0 set (Thumb).
    assert_eq!(s.regs[14], (ROM + 0x0C) | 1);
}

#[test]
fn thumb_bl_backwards() {
    // BL to ROM+0x00 from ROM+0x08. Offset from PC (ROM+0x0C) is -0x0C:
    // upper half all ones, lower 11 bits = (-0x0C >> 1) & 0x7FF = 0x7FA.
    let (cpu, _) = run_thumb(&[0xF7FF, 0xFFFA], 2);
    let s = cpu.state();
    assert_eq!(s.regs[15], ROM);
    assert_eq!(s.regs[14], (ROM + 0x0C) | 1);
}

#[test]
fn thumb_push_then_pop() {
    let code = [
        0x2001, // MOV r0, #1
        0x2102, // MOV r1, #2
        0xB503, // PUSH {r0, r1, lr}
        0x2000, // MOV r0, #0
        0x2100, // MOV r1, #0
        0xBC0C, // POP {r2, r3}
    ];
    let (cpu, bus) = run_thumb(&code, code.len());
    assert_eq!((cpu.regs[2], cpu.regs[3]), (1, 2));
    // Three words pushed, two popped: LR's copy is still on the stack.
    assert_eq!(cpu.regs[13], 0x0300_7F00 - 4);
    assert_eq!(bus.peek32(0x0300_7F00 - 4), cpu.regs[14]);
}

#[test]
fn thumb_empty_store_list_stores_pc_and_moves_base_by_0x40() {
    let code = [
        0x2003, // MOV r0, #3
        0x0600, // LSL r0, r0, #24  → r0 = 0x0300_0000 (IWRAM)
        0xC000, // STMIA r0!, {}    at ROM+0x0C
    ];
    let (cpu, bus) = run_thumb(&code, code.len());
    assert_eq!(cpu.regs[0], 0x0300_0040);
    assert_eq!(bus.peek32(0x0300_0000), ROM + 0x0C + 6);
}

#[test]
fn thumb_store_multiple_with_base_in_list() {
    let code = [
        0x2003, // MOV r0, #3
        0x0600, // LSL r0, r0, #24  → r0 = 0x0300_0000
        0x2107, // MOV r1, #7
        0xC003, // STMIA r0!, {r0, r1}: r0 is first, so its old value is stored
    ];
    let (cpu, bus) = run_thumb(&code, code.len());
    assert_eq!(cpu.regs[0], 0x0300_0008);
    assert_eq!(bus.peek32(0x0300_0000), 0x0300_0000);
    assert_eq!(bus.peek32(0x0300_0004), 7);

    // Base not first in the list: the new (written-back) value is stored.
    let code = [
        0x2003, // MOV r0, #3
        0x0600, // LSL r0, r0, #24
        0x1C01, // ADD r1, r0, #0   → r1 = 0x0300_0000
        0x2000, // MOV r0, #0
        0xC103, // STMIA r1!, {r0, r1}: r1 is second → stores 0x0300_0008
    ];
    let (cpu, bus) = run_thumb(&code, code.len());
    assert_eq!(cpu.regs[1], 0x0300_0008);
    assert_eq!(bus.peek32(0x0300_0004), 0x0300_0008);
}

#[test]
fn thumb_pop_pc_stays_in_thumb() {
    let code = [
        0xA001, // ADD r0, PC, #4  → r0 = ROM+0x10 (word-aligned PC + 4)
        0x3001, // ADD r0, #1      → ROM+0x11 (bit 0 set)
        0xB401, // PUSH {r0}
        0xBD00, // POP {pc}: ARMv4 ignores bit 0, stays in Thumb
    ];
    let (cpu, _) = run_thumb(&code, code.len());
    assert!(cpu.thumb());
    assert_eq!(cpu.state().regs[15], ROM + 0x10);
}

// ── Timing ────────────────────────────────────────────────────────────────
// ROM at power-on (WAITCNT = 0): a 32-bit fetch is two 16-bit trips, so N
// costs 5 + 3 = 8 cycles and S costs 3 + 3 = 6.

#[test]
fn arm_branch_costs_2s_plus_1n() {
    let (mut cpu, mut bus) = machine(&[0xEAFF_FFFE], &[]); // b .
    let before = bus.now();
    cpu.step(&mut bus);
    assert_eq!(bus.now() - before, 6 + 8 + 6); // S (own fetch) + N + S (refill)
}

#[test]
fn arm_data_processing_costs_1s() {
    let (mut cpu, mut bus) = machine(&[0xE1A0_0000], &[]); // mov r0, r0
    let before = bus.now();
    cpu.step(&mut bus);
    assert_eq!(bus.now() - before, 6);
}

#[test]
fn arm_load_costs_data_access_plus_internal_cycle_and_breaks_the_fetch_sequence() {
    let (mut cpu, mut bus) = machine(
        &[
            0xE3A0_1403, // mov r1, #0x0300_0000
            0xE591_0000, // ldr r0, [r1]
            0xE1A0_0000, // mov r0, r0
        ],
        &[],
    );
    cpu.step(&mut bus);
    let t0 = bus.now();
    cpu.step(&mut bus); // ldr: S fetch (6) + IWRAM N (1) + internal (1)
    let t1 = bus.now();
    cpu.step(&mut bus); // mov: its fetch is now non-sequential (8)
    let t2 = bus.now();
    assert_eq!(t1 - t0, 8);
    assert_eq!(t2 - t1, 8);
}

#[test]
fn arm_multiply_stops_early_on_small_multipliers() {
    // mul r0, r1, r2 with r2 = 0 (1 internal cycle) and then r2 = -1 (signed
    // multiply: all-ones top bytes also stop early, so also 1).
    let (mut cpu, mut bus) = machine(
        &[
            0xE000_0291, // mul r0, r1, r2   (r2 = 0)
            0xE3E0_2000, // mvn r2, #0       (r2 = 0xFFFF_FFFF)
            0xE000_0291, // mul r0, r1, r2
            0xE3A0_2401, // mov r2, #0x0100_0000
            0xE000_0291, // mul r0, r1, r2   (top byte non-zero: 4 cycles)
        ],
        &[],
    );
    let mut costs = Vec::new();
    for _ in 0..5 {
        let t = bus.now();
        cpu.step(&mut bus);
        costs.push(bus.now() - t);
    }
    // After the internal cycles the next fetch is non-sequential (8).
    assert_eq!(costs, [6 + 1, 8, 6 + 1, 8, 6 + 4]);
}

#[test]
fn thumb_fetches_are_halfwords() {
    // In Thumb, ROM fetches are 16-bit: S = 3 cycles at power-on.
    let (mut cpu, mut bus) = run_thumb(&[0x2001], 0); // MOV r0, #1
    let t = bus.now();
    cpu.step(&mut bus);
    assert_eq!(bus.now() - t, 3);
}
