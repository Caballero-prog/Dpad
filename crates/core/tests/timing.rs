//! How long instructions take when they run from the cartridge, with its
//! read-ahead ("prefetch") on and off, against a real GBA.
//!
//! The small programs, how they are measured and the cycles expected come from
//! the timing tests of mGBA's suite (https://github.com/mgba-emu/suite,
//! Copyright (c) 2015 Jeffrey Pfau, MIT licence, in
//! `test-roms/mgba-suite/LICENSE`); the programs are written here as machine
//! code, so no GBA compiler is needed. The suite's other tests (more
//! multiplies, DMA, BIOS functions) are left out.
//!
//! Each program runs between starting timer 0 and reading it. The same without
//! a program in between (the calibration) is taken off.

use dpad_core::Gba;

/// The `WAITCNT` settings measured: read-ahead is bit 14 (`0x4000`).
const WAITCNT: [u16; 8] = [
    0x0000, 0x4000, 0x0004, 0x4004, 0x0010, 0x4010, 0x0014, 0x4014,
];

struct Case {
    name: &'static str,
    /// What r3 holds at the start. (r2 holds 0xFF.)
    r3: u32,
    arm: &'static [u32],
    /// Empty: ARM only.
    thumb: &'static [u16],
    /// Cycles on a real GBA, for each of `WAITCNT`.
    arm_cycles: [i32; 8],
    thumb_cycles: [i32; 8],
}

/// A ROM that sets `WAITCNT`, starts timer 0, runs the program and leaves the
/// timer's value in r2.
fn rom(waitcnt: u16, r3: u32, program: Program) -> Vec<u8> {
    const START: usize = 0xC0;
    const POOL: usize = 0x200;
    let mut rom = vec![0; POOL];
    rom[..4].copy_from_slice(&0xEA00_002E_u32.to_le_bytes()); // b START
    rom[0xB2] = 0x96; // every GBA ROM has this
    let mut at = START;
    let arm = |rom: &mut Vec<u8>, at: &mut usize, op: u32| {
        rom[*at..*at + 4].copy_from_slice(&op.to_le_bytes());
        *at += 4;
    };
    let thumb = |rom: &mut Vec<u8>, at: &mut usize, op: u16| {
        rom[*at..*at + 2].copy_from_slice(&op.to_le_bytes());
        *at += 2;
    };
    // Constants, after the code as a compiler puts them.
    let code = START + 7 * 4;
    let pool = [
        u32::from(waitcnt),
        0x0400_0204, // WAITCNT
        0xFF,
        r3,
        0x0800_0001 + code as u32, // the Thumb code
        0x0400_0100,               // timer 0
        0x0080_0000,               // timer 0: from 0, on
    ];
    for value in pool {
        rom.extend(value.to_le_bytes());
    }
    let ldr = |at: usize, r: u32, n: usize| 0xE59F_0000 | r << 12 | (POOL + n * 4 - at - 8) as u32;
    let load = ldr(at, 0, 0);
    arm(&mut rom, &mut at, load);
    let load = ldr(at, 1, 1);
    arm(&mut rom, &mut at, load);
    arm(&mut rom, &mut at, 0xE581_0000); // str r0, [r1]
    let load = ldr(at, 2, 2);
    arm(&mut rom, &mut at, load);
    let load = ldr(at, 3, 3);
    arm(&mut rom, &mut at, load);
    match program {
        Program::Arm(program) => {
            at = code;
            // Two nops where the Thumb one jumps.
            rom[code - 8..code].copy_from_slice(&[0, 0, 0xA0, 0xE1, 0, 0, 0xA0, 0xE1]);
            let load = ldr(at, 0, 5);
            arm(&mut rom, &mut at, load);
            arm(&mut rom, &mut at, 0xE3A0_1502); // mov r1, #0x800000
            arm(&mut rom, &mut at, 0xE580_1000); // str r1, [r0]
            for &op in program {
                arm(&mut rom, &mut at, op);
            }
            arm(&mut rom, &mut at, 0xE1D0_20B0); // ldrh r2, [r0]
            arm(&mut rom, &mut at, 0xEAFF_FFFE); // b here
        }
        Program::Thumb(program) => {
            let load = ldr(at, 4, 4);
            arm(&mut rom, &mut at, load);
            arm(&mut rom, &mut at, 0xE12F_FF14); // bx r4
            for (r, n) in [(0, 5), (1, 6)] {
                let offset = (POOL + n * 4 - ((at + 4) & !3)) / 4;
                thumb(&mut rom, &mut at, 0x4800 | r << 8 | offset as u16);
            }
            thumb(&mut rom, &mut at, 0x6001); // str r1, [r0]
            for &op in program {
                thumb(&mut rom, &mut at, op);
            }
            thumb(&mut rom, &mut at, 0x8802); // ldrh r2, [r0]
            thumb(&mut rom, &mut at, 0xE7FE); // b here
        }
    }
    rom
}

#[derive(Clone, Copy)]
enum Program {
    Arm(&'static [u32]),
    Thumb(&'static [u16]),
}

fn timer(waitcnt: u16, r3: u32, program: Program) -> i32 {
    let mut gba = Gba::new(rom(waitcnt, r3, program)).unwrap();
    gba.run_frame();
    gba.cpu_state().regs[2] as i32
}

#[test]
fn cartridge_code_takes_as_long_as_on_a_real_gba() {
    let mut wrong = Vec::new();
    for case in CASES {
        let modes = [
            (
                "ARM",
                Program::Arm(case.arm),
                Program::Arm(&[]),
                case.arm_cycles,
            ),
            (
                "Thumb",
                Program::Thumb(case.thumb),
                Program::Thumb(&[]),
                case.thumb_cycles,
            ),
        ];
        for (mode, program, nothing, expected) in modes {
            if mode == "Thumb" && case.thumb.is_empty() {
                continue;
            }
            let cycles = WAITCNT
                .map(|waitcnt| timer(waitcnt, case.r3, program) - timer(waitcnt, case.r3, nothing));
            if cycles != expected {
                wrong.push(format!(
                    "{mode:5} {:40} {cycles:?}, a real GBA {expected:?}",
                    case.name
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

const CASES: &[Case] = &[
    Case {
        name: "nop",
        r3: 0x0,
        arm: &[0xE1A00000],
        thumb: &[0x46C0],
        arm_cycles: [6, 6, 6, 6, 4, 4, 4, 4],
        thumb_cycles: [3, 3, 3, 3, 2, 2, 2, 2],
    },
    Case {
        name: "nop / nop",
        r3: 0x0,
        arm: &[0xE1A00000, 0xE1A00000],
        thumb: &[0x46C0, 0x46C0],
        arm_cycles: [12, 12, 12, 12, 8, 8, 8, 8],
        thumb_cycles: [6, 6, 6, 6, 4, 4, 4, 4],
    },
    Case {
        name: "ldrh r2, [sp]",
        r3: 0x0,
        arm: &[0xE1DD20B0],
        thumb: &[0x9A00],
        arm_cycles: [10, 6, 9, 6, 9, 4, 8, 4],
        thumb_cycles: [7, 3, 6, 3, 7, 3, 6, 3],
    },
    Case {
        name: "ldrh r2, [sp] / nop",
        r3: 0x0,
        arm: &[0xE1DD20B0, 0xE1A00000],
        thumb: &[0x9A00, 0x46C0],
        arm_cycles: [16, 12, 15, 12, 13, 8, 12, 8],
        thumb_cycles: [10, 6, 9, 6, 9, 4, 8, 4],
    },
    Case {
        name: "nop / ldrh r2, [sp]",
        r3: 0x0,
        arm: &[0xE1A00000, 0xE1DD20B0],
        thumb: &[0x46C0, 0x9A00],
        arm_cycles: [16, 12, 15, 12, 13, 8, 12, 8],
        thumb_cycles: [10, 6, 9, 6, 9, 5, 8, 5],
    },
    Case {
        name: "nop / ldrh r2, [sp] / nop",
        r3: 0x0,
        arm: &[0xE1A00000, 0xE1DD20B0, 0xE1A00000],
        thumb: &[0x46C0, 0x9A00, 0x46C0],
        arm_cycles: [22, 18, 21, 18, 17, 12, 16, 12],
        thumb_cycles: [13, 9, 12, 9, 11, 6, 10, 6],
    },
    Case {
        name: "ldrh r2, [#0x08000000]",
        r3: 0x8000000,
        arm: &[0xE1D320B0],
        thumb: &[0x881A],
        arm_cycles: [14, 14, 12, 12, 13, 13, 11, 11],
        thumb_cycles: [11, 11, 9, 9, 11, 11, 9, 9],
    },
    Case {
        name: "ldrh r2, [#0x08000000] / nop",
        r3: 0x8000000,
        arm: &[0xE1D320B0, 0xE1A00000],
        thumb: &[0x881A, 0x46C0],
        arm_cycles: [20, 20, 18, 18, 17, 17, 15, 15],
        thumb_cycles: [14, 14, 12, 12, 13, 13, 11, 11],
    },
    Case {
        name: "nop / ldrh r2, [#0x08000000]",
        r3: 0x8000000,
        arm: &[0xE1A00000, 0xE1D320B0],
        thumb: &[0x46C0, 0x881A],
        arm_cycles: [20, 20, 18, 18, 17, 17, 15, 15],
        thumb_cycles: [14, 14, 12, 12, 13, 13, 11, 11],
    },
    Case {
        name: "ldr r2, [#0x08000000]",
        r3: 0x8000000,
        arm: &[0xE5932000],
        thumb: &[0x681A],
        arm_cycles: [17, 17, 15, 15, 15, 15, 13, 13],
        thumb_cycles: [14, 14, 12, 12, 13, 13, 11, 11],
    },
    Case {
        name: "ldr r2, [#0x08000000] / nop",
        r3: 0x8000000,
        arm: &[0xE5932000, 0xE1A00000],
        thumb: &[0x681A, 0x46C0],
        arm_cycles: [23, 23, 21, 21, 19, 19, 17, 17],
        thumb_cycles: [17, 17, 15, 15, 15, 15, 13, 13],
    },
    Case {
        name: "nop / ldr r2, [#0x08000000]",
        r3: 0x8000000,
        arm: &[0xE1A00000, 0xE5932000],
        thumb: &[0x46C0, 0x681A],
        arm_cycles: [23, 23, 21, 21, 19, 19, 17, 17],
        thumb_cycles: [17, 17, 15, 15, 15, 15, 13, 13],
    },
    Case {
        name: "ldr r2, [sp]",
        r3: 0x0,
        arm: &[0xE59D2000],
        thumb: &[0x9A00],
        arm_cycles: [10, 6, 9, 6, 9, 4, 8, 4],
        thumb_cycles: [7, 3, 6, 3, 7, 3, 6, 3],
    },
    Case {
        name: "strh r3, [sp]",
        r3: 0x0,
        arm: &[0xE1CD30B0],
        thumb: &[0x9300],
        arm_cycles: [9, 6, 8, 6, 8, 4, 7, 4],
        thumb_cycles: [6, 3, 5, 3, 6, 2, 5, 2],
    },
    Case {
        name: "strh r3, [sp] / nop",
        r3: 0x0,
        arm: &[0xE1CD30B0, 0xE1A00000],
        thumb: &[0x9300, 0x46C0],
        arm_cycles: [15, 12, 14, 12, 12, 8, 11, 8],
        thumb_cycles: [9, 6, 8, 6, 8, 4, 7, 4],
    },
    Case {
        name: "nop / strh r3, [sp]",
        r3: 0x0,
        arm: &[0xE1A00000, 0xE1CD30B0],
        thumb: &[0x46C0, 0x9300],
        arm_cycles: [15, 12, 14, 12, 12, 8, 11, 8],
        thumb_cycles: [9, 6, 8, 6, 8, 4, 7, 4],
    },
    Case {
        name: "nop / strh r3, [sp] / nop",
        r3: 0x0,
        arm: &[0xE1A00000, 0xE1CD30B0, 0xE1A00000],
        thumb: &[0x46C0, 0x9300, 0x46C0],
        arm_cycles: [21, 18, 20, 18, 16, 12, 15, 12],
        thumb_cycles: [12, 9, 11, 9, 10, 6, 9, 6],
    },
    Case {
        name: "ldr r2, [sp] x2",
        r3: 0x0,
        arm: &[0xE59D2000, 0xE59D2000],
        thumb: &[0x9A00, 0x9A00],
        arm_cycles: [20, 12, 18, 12, 18, 8, 16, 8],
        thumb_cycles: [14, 6, 12, 6, 14, 6, 12, 6],
    },
    Case {
        name: "ldr r2, [#0x08000000] / ldr r2, [sp]",
        r3: 0x8000000,
        arm: &[0xE5932000, 0xE59D2000],
        thumb: &[0x681A, 0x9A00],
        arm_cycles: [27, 23, 24, 21, 24, 19, 21, 17],
        thumb_cycles: [21, 17, 18, 15, 20, 16, 17, 14],
    },
    Case {
        name: "ldr r2, [sp] / ldr r2, [#0x08000000]",
        r3: 0x8000000,
        arm: &[0xE59D2000, 0xE5932000],
        thumb: &[0x9A00, 0x681A],
        arm_cycles: [27, 23, 24, 21, 24, 19, 21, 17],
        thumb_cycles: [21, 17, 18, 15, 20, 17, 17, 15],
    },
    Case {
        name: "ldr r2, [#0x08000000] x2",
        r3: 0x8000000,
        arm: &[0xE5932000, 0xE5932000],
        thumb: &[0x681A, 0x681A],
        arm_cycles: [34, 34, 30, 30, 30, 30, 26, 26],
        thumb_cycles: [28, 28, 24, 24, 26, 26, 22, 22],
    },
    Case {
        name: "str r3, [sp] x2",
        r3: 0x0,
        arm: &[0xE58D3000, 0xE58D3000],
        thumb: &[0x9300, 0x9300],
        arm_cycles: [18, 12, 16, 12, 16, 8, 14, 8],
        thumb_cycles: [12, 6, 10, 6, 12, 4, 10, 4],
    },
    Case {
        name: "ldr r2, [sp] / str r2, [sp]",
        r3: 0x0,
        arm: &[0xE59D2000, 0xE58D2000],
        thumb: &[0x9A00, 0x9200],
        arm_cycles: [19, 12, 17, 12, 17, 8, 15, 8],
        thumb_cycles: [13, 6, 11, 6, 13, 5, 11, 5],
    },
    Case {
        name: "str r3, [sp] / ldr r3, [sp]",
        r3: 0x0,
        arm: &[0xE58D3000, 0xE59D3000],
        thumb: &[0x9300, 0x9B00],
        arm_cycles: [19, 12, 17, 12, 17, 8, 15, 8],
        thumb_cycles: [13, 6, 11, 6, 13, 5, 11, 5],
    },
    Case {
        name: "ldmia sp, {r2}",
        r3: 0x0,
        arm: &[0xE89D0004],
        thumb: &[],
        arm_cycles: [10, 6, 9, 6, 9, 4, 8, 4],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "ldmia sp, {r2, r3}",
        r3: 0x0,
        arm: &[0xE89D000C],
        thumb: &[],
        arm_cycles: [11, 6, 10, 6, 10, 4, 9, 4],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "ldmia sp, {r2-r7}",
        r3: 0x0,
        arm: &[0xE89D00FC],
        thumb: &[],
        arm_cycles: [15, 8, 14, 8, 14, 8, 13, 8],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "ldmia sp, {r2-r7} x2",
        r3: 0x0,
        arm: &[0xE89D00FC, 0xE89D00FC],
        thumb: &[],
        arm_cycles: [30, 16, 28, 16, 28, 16, 26, 16],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "stmia sp, {r2}",
        r3: 0x0,
        arm: &[0xE88D0004],
        thumb: &[],
        arm_cycles: [9, 6, 8, 6, 8, 4, 7, 4],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "stmia sp, {r2, r3}",
        r3: 0x0,
        arm: &[0xE88D000C],
        thumb: &[],
        arm_cycles: [10, 6, 9, 6, 9, 4, 8, 4],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "stmia sp, {r2-r7}",
        r3: 0x0,
        arm: &[0xE88D00FC],
        thumb: &[],
        arm_cycles: [14, 7, 13, 7, 13, 7, 12, 7],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "stmia sp, {r2-r7} x2",
        r3: 0x0,
        arm: &[0xE88D00FC, 0xE88D00FC],
        thumb: &[],
        arm_cycles: [28, 14, 26, 14, 26, 14, 24, 14],
        thumb_cycles: [0, 0, 0, 0, 0, 0, 0, 0],
    },
    Case {
        name: "mul #0x00000000, #0xFF",
        r3: 0x0,
        arm: &[0xE0030392],
        thumb: &[0x4353],
        arm_cycles: [9, 6, 8, 6, 8, 4, 7, 4],
        thumb_cycles: [6, 3, 5, 3, 6, 2, 5, 2],
    },
    Case {
        name: "mul #0x00005678, #0xFF",
        r3: 0x5678,
        arm: &[0xE0030392],
        thumb: &[0x4353],
        arm_cycles: [10, 6, 9, 6, 9, 4, 8, 4],
        thumb_cycles: [7, 3, 6, 3, 7, 3, 6, 3],
    },
    Case {
        name: "mul #0x00345678, #0xFF",
        r3: 0x345678,
        arm: &[0xE0030392],
        thumb: &[0x4353],
        arm_cycles: [11, 6, 10, 6, 10, 4, 9, 4],
        thumb_cycles: [8, 4, 7, 4, 8, 4, 7, 4],
    },
    Case {
        name: "mul #0x12345678, #0xFF",
        r3: 0x12345678,
        arm: &[0xE0030392],
        thumb: &[0x4353],
        arm_cycles: [12, 6, 11, 6, 11, 5, 10, 5],
        thumb_cycles: [9, 5, 8, 5, 9, 5, 8, 5],
    },
    Case {
        name: "b pc",
        r3: 0x0,
        arm: &[0xEA000000, 0xE1A00000, 0xE1A00000],
        thumb: &[0xE000, 0x46C0, 0x46C0],
        arm_cycles: [26, 26, 25, 25, 19, 19, 18, 18],
        thumb_cycles: [14, 14, 13, 13, 11, 11, 10, 10],
    },
    Case {
        name: "Trivial loop",
        r3: 0x0,
        arm: &[0xE3A02000, 0xE3A03010, 0xE2822001, 0xE1520003, 0x1AFFFFFC],
        thumb: &[0x2200, 0x2310, 0x3201, 0x429A, 0xD1FC],
        arm_cycles: [510, 510, 495, 495, 365, 365, 350, 350],
        thumb_cycles: [270, 270, 255, 255, 205, 205, 190, 190],
    },
];
