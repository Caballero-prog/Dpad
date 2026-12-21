//! The disassembler: turns ARM and Thumb instructions into text, for the
//! debug panel (`Gba::disassemble`).
//!
//! It decodes in exactly the order `arm.rs` and `thumb.rs` do (the same
//! masks, the same branches), so it always names the instruction the CPU
//! would run, odd corners included. It only reads the instruction word.
//!
//! Style: lowercase, classic ARM syntax (GBATEK's Thumb names, no `s`
//! suffixes in Thumb). Immediates under 10 are decimal, others `0x` hex;
//! shift amounts are always decimal (`#32`);
//! addresses are 8 hex digits. Branches show their target, and PC-relative
//! loads the address they read (`; =0x...`).

/// Register names: r0–r12, then sp, lr, pc.
fn reg(r: u32) -> &'static str {
    const NAMES: [&str; 16] = [
        "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp",
        "lr", "pc",
    ];
    NAMES[(r & 0xF) as usize]
}

/// Condition suffixes; AL (always) has none.
fn cond(c: u32) -> &'static str {
    const NAMES: [&str; 16] = [
        "eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "",
        "nv",
    ];
    NAMES[(c & 0xF) as usize]
}

fn bit(op: u32, n: u32) -> bool {
    op & (1 << n) != 0
}

fn field(op: u32, shift: u32) -> u32 {
    (op >> shift) & 0xF
}

/// An immediate: decimal under 10, hex above.
fn imm(value: u32) -> String {
    if value < 10 {
        format!("#{value}")
    } else {
        format!("#0x{value:X}")
    }
}

fn address(value: u32) -> String {
    format!("0x{value:08X}")
}

fn sign_extend(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    ((value << shift) as i32 >> shift) as u32
}

/// A register list, with runs grouped: `{r0-r3, r5, lr}`.
fn reg_list(list: u32) -> String {
    let mut parts = Vec::new();
    let mut r = 0;
    while r < 16 {
        if list & (1 << r) == 0 {
            r += 1;
            continue;
        }
        let start = r;
        while r + 1 < 16 && list & (1 << (r + 1)) != 0 {
            r += 1;
        }
        parts.push(match r - start {
            0 => reg(start).to_string(),
            1 => format!("{}, {}", reg(start), reg(r)),
            _ => format!("{}-{}", reg(start), reg(r)),
        });
        r += 1;
    }
    format!("{{{}}}", parts.join(", "))
}

/// The BIOS function an `swi` number calls (GBATEK names).
pub fn swi_name(number: u32) -> Option<&'static str> {
    Some(match number {
        0x00 => "SoftReset",
        0x01 => "RegisterRamReset",
        0x02 => "Halt",
        0x03 => "Stop",
        0x04 => "IntrWait",
        0x05 => "VBlankIntrWait",
        0x06 => "Div",
        0x07 => "DivArm",
        0x08 => "Sqrt",
        0x09 => "ArcTan",
        0x0A => "ArcTan2",
        0x0B => "CpuSet",
        0x0C => "CpuFastSet",
        0x0D => "GetBiosChecksum",
        0x0E => "BgAffineSet",
        0x0F => "ObjAffineSet",
        0x10 => "BitUnPack",
        0x11 => "LZ77UnCompWram",
        0x12 => "LZ77UnCompVram",
        0x13 => "HuffUnComp",
        0x14 => "RLUnCompWram",
        0x15 => "RLUnCompVram",
        0x16 => "Diff8bitUnFilterWram",
        0x17 => "Diff8bitUnFilterVram",
        0x18 => "Diff16bitUnFilter",
        0x19 => "SoundBias",
        0x1F => "MidiKey2Freq",
        _ => return None,
    })
}

fn swi(number: u32, suffix: &str) -> String {
    match swi_name(number) {
        Some(name) => format!("swi{suffix} 0x{number:02X} ; {name}"),
        None => format!("swi{suffix} 0x{number:02X}"),
    }
}

// ── ARM ──────────────────────────────────────────────────────────────────

/// One ARM instruction `op` at `addr`.
pub fn arm(op: u32, addr: u32) -> String {
    let c = cond(op >> 28);
    match (op >> 25) & 7 {
        0b000 => {
            if op & 0x0FFF_FFF0 == 0x012F_FF10 {
                format!("bx{c} {}", reg(op))
            } else if op & 0x0FC0_00F0 == 0x0000_0090 {
                arm_multiply(op, c)
            } else if op & 0x0F80_00F0 == 0x0080_0090 {
                arm_multiply_long(op, c)
            } else if op & 0x0FB0_0FF0 == 0x0100_0090 {
                let b = if bit(op, 22) { "b" } else { "" };
                format!(
                    "swp{c}{b} {}, {}, [{}]",
                    reg(field(op, 12)),
                    reg(op),
                    reg(field(op, 16))
                )
            } else if op & 0x0E00_0090 == 0x0000_0090 {
                arm_halfword(op, c, addr)
            } else if op & 0x0D90_0000 == 0x0100_0000 {
                arm_psr(op, c)
            } else {
                arm_data_processing(op, c)
            }
        }
        0b001 => {
            if op & 0x0D90_0000 == 0x0100_0000 {
                arm_psr(op, c)
            } else {
                arm_data_processing(op, c)
            }
        }
        0b011 if bit(op, 4) => "undefined".into(),
        0b010 | 0b011 => arm_single(op, c, addr),
        0b100 => arm_block(op, c),
        0b101 => {
            let offset = (((op & 0x00FF_FFFF) << 8) as i32 >> 6) as u32;
            let name = if bit(op, 24) { "bl" } else { "b" };
            format!(
                "{name}{c} {}",
                address(addr.wrapping_add(8).wrapping_add(offset))
            )
        }
        0b111 if bit(op, 24) => swi((op >> 16) & 0xFF, c),
        _ => "undefined".into(),
    }
}

fn arm_multiply(op: u32, c: &str) -> String {
    let s = if bit(op, 20) { "s" } else { "" };
    let (rd, rm, rs) = (reg(field(op, 16)), reg(op), reg(field(op, 8)));
    if bit(op, 21) {
        format!("mla{c}{s} {rd}, {rm}, {rs}, {}", reg(field(op, 12)))
    } else {
        format!("mul{c}{s} {rd}, {rm}, {rs}")
    }
}

fn arm_multiply_long(op: u32, c: &str) -> String {
    let name = match (bit(op, 22), bit(op, 21)) {
        (false, false) => "umull",
        (false, true) => "umlal",
        (true, false) => "smull",
        (true, true) => "smlal",
    };
    let s = if bit(op, 20) { "s" } else { "" };
    format!(
        "{name}{c}{s} {}, {}, {}, {}",
        reg(field(op, 12)),
        reg(field(op, 16)),
        reg(op),
        reg(field(op, 8))
    )
}

/// A shifted register operand: `r1`, `r1, lsl #2`, `r1, rrx`, `r1, lsl r2`.
fn shifted_register(op: u32) -> String {
    const SHIFTS: [&str; 4] = ["lsl", "lsr", "asr", "ror"];
    let rm = reg(op);
    let kind = (op >> 5) & 3;
    let name = SHIFTS[kind as usize];
    if bit(op, 4) {
        return format!("{rm}, {name} {}", reg(field(op, 8)));
    }
    match ((op >> 7) & 0x1F, kind) {
        (0, 0) => rm.to_string(),
        (0, 3) => format!("{rm}, rrx"),
        (0, _) => format!("{rm}, {name} #32"),
        (amount, _) => format!("{rm}, {name} #{amount}"),
    }
}

fn arm_data_processing(op: u32, c: &str) -> String {
    const NAMES: [&str; 16] = [
        "and", "eor", "sub", "rsb", "add", "adc", "sbc", "rsc", "tst", "teq", "cmp", "cmn", "orr",
        "mov", "bic", "mvn",
    ];
    let opcode = field(op, 21);
    let name = NAMES[opcode as usize];
    let operand = if bit(op, 25) {
        imm((op & 0xFF).rotate_right(field(op, 8) * 2))
    } else {
        shifted_register(op)
    };
    let (rd, rn) = (reg(field(op, 12)), reg(field(op, 16)));
    match opcode {
        // Compares always set the flags: no `s`.
        0x8..=0xB => format!("{name}{c} {rn}, {operand}"),
        _ => {
            let s = if bit(op, 20) { "s" } else { "" };
            if opcode == 0xD || opcode == 0xF {
                format!("{name}{c}{s} {rd}, {operand}")
            } else {
                format!("{name}{c}{s} {rd}, {rn}, {operand}")
            }
        }
    }
}

fn arm_psr(op: u32, c: &str) -> String {
    let psr = if bit(op, 22) { "spsr" } else { "cpsr" };
    if !bit(op, 21) {
        return format!("mrs{c} {}, {psr}", reg(field(op, 12)));
    }
    let fields: String = [(19, 'f'), (18, 's'), (17, 'x'), (16, 'c')]
        .into_iter()
        .filter(|&(b, _)| bit(op, b))
        .map(|(_, f)| f)
        .collect();
    let source = if bit(op, 25) {
        imm((op & 0xFF).rotate_right(field(op, 8) * 2))
    } else {
        reg(op).to_string()
    };
    format!("msr{c} {psr}_{fields}, {source}")
}

/// `[rn, #off]`, `[rn, -rm]!`, `[rn], #4`…, and for PC-relative literals
/// the address read.
fn transfer_address(op: u32, offset: Option<u32>, register: String, addr: u32) -> String {
    let rn = field(op, 16);
    let pre = bit(op, 24);
    let up = bit(op, 23);
    let sign = if up { "" } else { "-" };
    let written = if pre && bit(op, 21) { "!" } else { "" };
    let part = match offset {
        Some(0) => None,
        Some(n) => Some(format!("#{sign}{}", &imm(n)[1..])),
        None => Some(format!("{sign}{register}")),
    };
    let text = match (pre, part) {
        (true, None) => format!("[{}]{written}", reg(rn)),
        (true, Some(p)) => format!("[{}, {p}]{written}", reg(rn)),
        (false, None) => format!("[{}]", reg(rn)),
        (false, Some(p)) => format!("[{}], {p}", reg(rn)),
    };
    match (rn, pre, offset) {
        (15, true, Some(n)) => {
            let base = addr.wrapping_add(8);
            let target = if up {
                base.wrapping_add(n)
            } else {
                base.wrapping_sub(n)
            };
            format!("{text} ; ={}", address(target))
        }
        _ => text,
    }
}

fn arm_halfword(op: u32, c: &str, addr: u32) -> String {
    let kind = match (op >> 5) & 3 {
        1 => "h",
        2 => "sb",
        _ => "sh",
    };
    let name = if bit(op, 20) { "ldr" } else { "str" };
    let offset = bit(op, 22).then_some(((op >> 4) & 0xF0) | (op & 0xF));
    let place = transfer_address(op, offset, reg(op).to_string(), addr);
    format!("{name}{c}{kind} {}, {place}", reg(field(op, 12)))
}

fn arm_single(op: u32, c: &str, addr: u32) -> String {
    let name = if bit(op, 20) { "ldr" } else { "str" };
    let b = if bit(op, 22) { "b" } else { "" };
    // Post-indexed with W set: the user-mode ("translated") form.
    let t = if !bit(op, 24) && bit(op, 21) { "t" } else { "" };
    let (offset, register) = if bit(op, 25) {
        (None, shifted_register(op & !(1 << 4)))
    } else {
        (Some(op & 0xFFF), String::new())
    };
    let place = transfer_address(op, offset, register, addr);
    format!("{name}{c}{b}{t} {}, {place}", reg(field(op, 12)))
}

fn arm_block(op: u32, c: &str) -> String {
    let load = bit(op, 20);
    let rn = field(op, 16);
    let written = bit(op, 21);
    let list = reg_list(op & 0xFFFF);
    let caret = if bit(op, 22) { "^" } else { "" };
    let mode = match (bit(op, 24), bit(op, 23)) {
        (false, true) => "ia",
        (true, true) => "ib",
        (false, false) => "da",
        (true, false) => "db",
    };
    // The usual stack forms read as push and pop.
    if rn == 13 && written && caret.is_empty() {
        match (load, mode) {
            (true, "ia") => return format!("pop{c} {list}"),
            (false, "db") => return format!("push{c} {list}"),
            _ => {}
        }
    }
    let name = if load { "ldm" } else { "stm" };
    let bang = if written { "!" } else { "" };
    format!("{name}{c}{mode} {}{bang}, {list}{caret}", reg(rn))
}

// ── Thumb ────────────────────────────────────────────────────────────────

/// Whether `op` is the first half of a Thumb `bl` (followed by the second).
pub fn thumb_bl_first(op: u16) -> bool {
    op >> 11 == 0b11110
}

/// Whether `op` is the second half of a Thumb `bl`.
pub fn thumb_bl_second(op: u16) -> bool {
    op >> 11 == 0b11111
}

/// A whole Thumb `bl` (both halves) at `addr`.
pub fn thumb_bl(first: u16, second: u16, addr: u32) -> String {
    let high = sign_extend(u32::from(first) & 0x7FF, 11) << 12;
    let low = (u32::from(second) & 0x7FF) << 1;
    format!(
        "bl {}",
        address(addr.wrapping_add(4).wrapping_add(high).wrapping_add(low))
    )
}

/// One Thumb instruction `op` at `addr`. The halves of `bl` alone read as
/// such; `Gba::disassemble` joins them with [`thumb_bl`].
pub fn thumb(op: u16, addr: u32) -> String {
    let op = u32::from(op);
    let lo = |shift: u32| reg((op >> shift) & 7);
    match op >> 13 {
        0b000 if (op >> 11) & 3 == 3 => {
            let name = if bit(op, 9) { "sub" } else { "add" };
            let n = (op >> 6) & 7;
            let operand = if bit(op, 10) {
                imm(n)
            } else {
                reg(n).to_string()
            };
            format!("{name} {}, {}, {operand}", lo(0), lo(3))
        }
        0b000 => {
            let name = ["lsl", "lsr", "asr"][((op >> 11) & 3) as usize];
            let amount = match (op >> 6) & 0x1F {
                0 if name != "lsl" => 32,
                n => n,
            };
            format!("{name} {}, {}, #{amount}", lo(0), lo(3))
        }
        0b001 => {
            let name = ["mov", "cmp", "add", "sub"][((op >> 11) & 3) as usize];
            format!("{name} {}, {}", lo(8), imm(op & 0xFF))
        }
        0b010 => match op >> 10 {
            0b010000 => {
                const NAMES: [&str; 16] = [
                    "and", "eor", "lsl", "lsr", "asr", "adc", "sbc", "ror", "tst", "neg", "cmp",
                    "cmn", "orr", "mul", "bic", "mvn",
                ];
                format!("{} {}, {}", NAMES[((op >> 6) & 0xF) as usize], lo(0), lo(3))
            }
            0b010001 => {
                let rd = (op & 7) | ((op >> 4) & 8);
                let rs = (op >> 3) & 0xF;
                match (op >> 8) & 3 {
                    0 => format!("add {}, {}", reg(rd), reg(rs)),
                    1 => format!("cmp {}, {}", reg(rd), reg(rs)),
                    2 => format!("mov {}, {}", reg(rd), reg(rs)),
                    _ => format!("bx {}", reg(rs)),
                }
            }
            0b010010 | 0b010011 => {
                let offset = (op & 0xFF) << 2;
                let target = (addr.wrapping_add(4) & !2).wrapping_add(offset);
                format!(
                    "ldr {}, [pc, {}] ; ={}",
                    lo(8),
                    imm(offset),
                    address(target)
                )
            }
            _ if !bit(op, 9) => {
                let name = ["str", "strb", "ldr", "ldrb"][((op >> 10) & 3) as usize];
                format!("{name} {}, [{}, {}]", lo(0), lo(3), lo(6))
            }
            _ => {
                let name = ["strh", "ldrsb", "ldrh", "ldrsh"][((op >> 10) & 3) as usize];
                format!("{name} {}, [{}, {}]", lo(0), lo(3), lo(6))
            }
        },
        0b011 => {
            let byte = bit(op, 12);
            let name = match (bit(op, 11), byte) {
                (false, false) => "str",
                (false, true) => "strb",
                (true, false) => "ldr",
                (true, true) => "ldrb",
            };
            let offset = (op >> 6) & 0x1F;
            let offset = if byte { offset } else { offset << 2 };
            format!("{name} {}, [{}, {}]", lo(0), lo(3), imm(offset))
        }
        0b100 if !bit(op, 12) => {
            let name = if bit(op, 11) { "ldrh" } else { "strh" };
            format!(
                "{name} {}, [{}, {}]",
                lo(0),
                lo(3),
                imm(((op >> 6) & 0x1F) << 1)
            )
        }
        0b100 => {
            let name = if bit(op, 11) { "ldr" } else { "str" };
            format!("{name} {}, [sp, {}]", lo(8), imm((op & 0xFF) << 2))
        }
        0b101 if !bit(op, 12) => {
            let offset = (op & 0xFF) << 2;
            if bit(op, 11) {
                format!("add {}, sp, {}", lo(8), imm(offset))
            } else {
                let target = (addr.wrapping_add(4) & !2).wrapping_add(offset);
                format!("add {}, pc, {} ; ={}", lo(8), imm(offset), address(target))
            }
        }
        0b101 if (op >> 8) & 0xF == 0 => {
            let name = if bit(op, 7) { "sub" } else { "add" };
            format!("{name} sp, {}", imm((op & 0x7F) << 2))
        }
        0b101 if (op >> 9) & 3 == 0b10 => {
            let pop = bit(op, 11);
            let mut list = op & 0xFF;
            if bit(op, 8) {
                list |= if pop { 1 << 15 } else { 1 << 14 };
            }
            format!("{} {}", if pop { "pop" } else { "push" }, reg_list(list))
        }
        0b110 if !bit(op, 12) => {
            let name = if bit(op, 11) { "ldmia" } else { "stmia" };
            format!("{name} {}!, {}", lo(8), reg_list(op & 0xFF))
        }
        0b110 => match (op >> 8) & 0xF {
            0xF => swi(op & 0xFF, ""),
            0xE => "undefined".into(),
            c => {
                let target = addr
                    .wrapping_add(4)
                    .wrapping_add(sign_extend(op & 0xFF, 8) << 1);
                format!("b{} {}", cond(c), address(target))
            }
        },
        // The remaining 0b101 forms land here too, as they do in the CPU.
        _ => match (op >> 11) & 3 {
            0b00 => {
                let target = addr
                    .wrapping_add(4)
                    .wrapping_add(sign_extend(op & 0x7FF, 11) << 1);
                format!("b {}", address(target))
            }
            0b10 => "bl (first half)".into(),
            0b11 => "bl (second half)".into(),
            _ => "undefined".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u32 = 0x0800_0100;

    #[test]
    fn arm_instructions() {
        let cases: &[(u32, &str)] = &[
            (0xE3A0_0012, "mov r0, #0x12"),
            (0xE3A0_1005, "mov r1, #5"),
            (0xE0810002, "add r0, r1, r2"),
            (0xE0910102, "adds r0, r1, r2, lsl #2"),
            (0xE1A00061, "mov r0, r1, rrx"),
            (0xE1A00021, "mov r0, r1, lsr #32"),
            (0xE1A00211, "mov r0, r1, lsl r2"),
            (0xE3500000, "cmp r0, #0"),
            (0x13A00001, "movne r0, #1"),
            (0xE3E00000, "mvn r0, #0"),
            (0xE3A004FF, "mov r0, #0xFF000000"),
            (0xEAFFFFFE, "b 0x08000100"),
            (0xEB000000, "bl 0x08000108"),
            (0xE12FFF11, "bx r1"),
            (0xE0000291, "mul r0, r1, r2"),
            (0xE0303291, "mlas r0, r1, r2, r3"),
            (0xE0810392, "umull r0, r1, r2, r3"),
            (0xE0E10392, "smlal r0, r1, r2, r3"),
            (0xE1020091, "swp r0, r1, [r2]"),
            (0xE1420091, "swpb r0, r1, [r2]"),
            (0xE10F0000, "mrs r0, cpsr"),
            (0xE14F0000, "mrs r0, spsr"),
            (0xE129F000, "msr cpsr_fc, r0"),
            (0xE328F20F, "msr cpsr_f, #0xF0000000"),
            (0xE5910004, "ldr r0, [r1, #4]"),
            (0xE5910000, "ldr r0, [r1]"),
            (0xE5310004, "ldr r0, [r1, #-4]!"),
            (0xE4910004, "ldr r0, [r1], #4"),
            (0xE5C10000, "strb r0, [r1]"),
            (0xE7910102, "ldr r0, [r1, r2, lsl #2]"),
            (0xE7110002, "ldr r0, [r1, -r2]"),
            (0xE59F0004, "ldr r0, [pc, #4] ; =0x0800010C"),
            (0xE4B10004, "ldrt r0, [r1], #4"),
            (0xE1D100B2, "ldrh r0, [r1, #2]"),
            (0xE19100D2, "ldrsb r0, [r1, r2]"),
            (0xE1F100F2, "ldrsh r0, [r1, #2]!"),
            (0xE0C100B2, "strh r0, [r1], #2"),
            (0xE92D4010, "push {r4, lr}"),
            (0xE8BD8010, "pop {r4, pc}"),
            (0xE8A1000F, "stmia r1!, {r0-r3}"),
            (0xE9110003, "ldmdb r1, {r0, r1}"),
            (0xE8D18000, "ldmia r1, {pc}^"),
            // The GBA BIOS reads an ARM swi's number from bits 16–23.
            (0xEF0B0000, "swi 0x0B ; CpuSet"),
            (0xEF050000, "swi 0x05 ; VBlankIntrWait"),
            (0xE7F000F0, "undefined"),
            (0xEE000000, "undefined"),
        ];
        for &(op, text) in cases {
            assert_eq!(arm(op, AT), text, "{op:#010X}");
        }
    }

    #[test]
    fn thumb_instructions() {
        let cases: &[(u16, &str)] = &[
            (0x0088, "lsl r0, r1, #2"),
            (0x0808, "lsr r0, r1, #32"),
            (0x1888, "add r0, r1, r2"),
            (0x1E48, "sub r0, r1, #1"),
            (0x2012, "mov r0, #0x12"),
            (0x2805, "cmp r0, #5"),
            (0x4008, "and r0, r1"),
            (0x4248, "neg r0, r1"),
            (0x4348, "mul r0, r1"),
            (0x4468, "add r0, sp"),
            (0x46C0, "mov r8, r8"),
            (0x4770, "bx lr"),
            (0x4801, "ldr r0, [pc, #4] ; =0x08000108"),
            (0x5088, "str r0, [r1, r2]"),
            (0x5C88, "ldrb r0, [r1, r2]"),
            (0x5288, "strh r0, [r1, r2]"),
            (0x5E88, "ldrsh r0, [r1, r2]"),
            (0x6848, "ldr r0, [r1, #4]"),
            (0x7848, "ldrb r0, [r1, #1]"),
            (0x8848, "ldrh r0, [r1, #2]"),
            (0x9001, "str r0, [sp, #4]"),
            (0xA001, "add r0, pc, #4 ; =0x08000108"),
            (0xA801, "add r0, sp, #4"),
            (0xB082, "sub sp, #8"),
            (0xB510, "push {r4, lr}"),
            (0xBD10, "pop {r4, pc}"),
            (0xBC0F, "pop {r0-r3}"),
            (0xC103, "stmia r1!, {r0, r1}"),
            (0xD1FE, "bne 0x08000100"),
            (0xDF0B, "swi 0x0B ; CpuSet"),
            (0xDE00, "undefined"),
            (0xE7FE, "b 0x08000100"),
            (0xE800, "undefined"),
            (0xF000, "bl (first half)"),
            (0xF801, "bl (second half)"),
        ];
        for &(op, text) in cases {
            assert_eq!(thumb(op, AT), text, "{op:#06X}");
        }
    }

    #[test]
    fn a_thumb_bl_pair_reads_as_one_call() {
        // bl +0x1000: high half 0x001, low half 0x000.
        assert_eq!(thumb_bl(0xF001, 0xF800, AT), "bl 0x08001104");
        // Backwards: high half all ones (−4096), low half 0x7FE.
        assert_eq!(thumb_bl(0xF7FF, 0xFFFE, AT), "bl 0x08000100");
    }

    #[test]
    fn every_thumb_value_and_many_arm_values_disassemble() {
        for op in 0..=u16::MAX {
            assert!(!thumb(op, AT).is_empty());
        }
        // A simple xorshift: the same 200 000 values every run.
        let mut x: u32 = 0x1234_5678;
        for _ in 0..200_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            assert!(!arm(x, AT).is_empty());
        }
    }
}
