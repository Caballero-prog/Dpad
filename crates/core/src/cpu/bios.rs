//! The BIOS functions games call with SWI, in Rust ("high-level emulation").
//! There is no BIOS image: when the CPU executes `SWI n`, function `n` runs
//! here and the game carries on with the next instruction.
//!
//! Register use and data formats follow GBATEK ("BIOS Functions"). Results
//! come back in r0, r1 and r3, as from the real BIOS. Memory goes through the
//! timed bus, so copies and decompression cost roughly what they should.

use std::f64::consts::TAU;

use super::{Cpu, IntrWait};
use crate::bus::{Bus, irq};
use crate::waitstates::Access::{NonSeq, Seq};

/// Where the game's interrupt handler marks interrupts as handled, for
/// IntrWait to see.
const BIOS_IF: u32 = 0x0300_7FF8;

/// Roughly what entering and leaving a BIOS function costs (exception entry,
/// the BIOS's dispatch, return).
const CALL_CYCLES: u32 = 30;

/// A function that takes longer than this lets interrupts in while it runs,
/// as the real BIOS does: a game's serial interrupt can't wait for a big
/// decompression (the link cable would lose a message).
const LONG: u64 = 1000;

impl Cpu {
    /// SWI: runs BIOS function `function`.
    pub(super) fn software_interrupt(&mut self, bus: &mut Bus, function: u32) {
        bus.idle(CALL_CYCLES);
        let start = bus.now();
        self.run_function(bus, function);
        // The work is done at once; the time it took then passes like a halt
        // that an interrupt ends (`Gba::step`). Nothing has happened in that
        // time yet: alarms only fire between steps.
        let took = bus.now() - start;
        if took > LONG {
            bus.rewind_to(start);
            self.bios_until = Some(start + took);
        }
    }

    fn run_function(&mut self, bus: &mut Bus, function: u32) {
        let r = self.regs;
        match function {
            0x00 => soft_reset(self, bus),
            0x01 => bus.register_ram_reset(r[0]),
            0x02 => self.halted = true, // Halt
            0x03 => {
                warn_once!("BIOS Stop treated as Halt");
                self.halted = true;
            }
            0x04 => self.intr_wait(bus, r[0] != 0, r[1] as u16),
            0x05 => self.intr_wait(bus, true, irq::VBLANK), // VBlankIntrWait
            0x06 => self.divide(r[0], r[1]),
            0x07 => self.divide(r[1], r[0]), // DivArm: arguments swapped
            0x08 => self.regs[0] = r[0].isqrt(),
            0x09 => self.regs[0] = arctan(r[0] as i16 as i32) as u32,
            0x0A => self.regs[0] = arctan2(r[0] as i16 as i32, r[1] as i16 as i32) as u32 & 0xFFFF,
            0x0B => cpu_set(bus, r[0], r[1], r[2]),
            0x0C => cpu_fast_set(bus, r[0], r[1], r[2]),
            0x0D => self.regs[0] = 0xBAAE_187F, // GetBiosChecksum
            0x0E => bg_affine_set(bus, r[0], r[1], r[2]),
            0x0F => obj_affine_set(bus, r[0], r[1], r[2], r[3]),
            0x10 => bit_unpack(bus, r[0], r[1], r[2]),
            0x11 | 0x12 => {
                let data = lz77(bus, r[0]);
                write_data(bus, r[1], &data);
            }
            0x13 => huffman(bus, r[0], r[1]),
            0x14 | 0x15 => {
                let data = run_length(bus, r[0]);
                write_data(bus, r[1], &data);
            }
            0x16 | 0x17 => {
                let data = diff8(bus, r[0]);
                write_data(bus, r[1], &data);
            }
            0x18 => diff16(bus, r[0], r[1]),
            0x19 => sound_bias(bus, r[0]),
            0x1F => self.regs[0] = midi_key_to_freq(bus, r[0], r[1], r[2]),
            _ => warn_once!("BIOS function {function:#04X} isn't emulated; skipped"),
        }
    }

    /// IntrWait / VBlankIntrWait: sleeps until the game's handler flags one of
    /// the `mask` interrupts at `BIOS_IF`. The waiting itself happens at the
    /// start of `Cpu::step`.
    fn intr_wait(&mut self, bus: &mut Bus, discard_old: bool, mask: u16) {
        bus.set_ime(true); // the BIOS forces IME on
        if discard_old {
            let flags = bus.read16(BIOS_IF, NonSeq);
            bus.write16(BIOS_IF, flags & !mask, NonSeq);
        }
        // The instruction after this SWI: the one at PC − 4 (ARM) / − 2 (Thumb).
        let resume = self.regs[15].wrapping_sub(if self.thumb() { 2 } else { 4 });
        self.intr_wait = Some(IntrWait { mask, resume });
    }

    /// Div: r0 = n / d, r1 = n % d, r3 = |n / d|, all signed.
    fn divide(&mut self, numerator: u32, denominator: u32) {
        let n = numerator as i32;
        let d = denominator as i32;
        if d == 0 {
            // The real BIOS doesn't fault; this is what it leaves behind.
            warn_once!("BIOS Div by zero");
            self.regs[0] = if n < 0 { -1i32 as u32 } else { 1 };
            self.regs[1] = n as u32;
            self.regs[3] = 1;
            return;
        }
        let quotient = n.wrapping_div(d);
        self.regs[0] = quotient as u32;
        self.regs[1] = n.wrapping_rem(d) as u32;
        self.regs[3] = quotient.unsigned_abs();
    }
}

/// Called at the instruction after an IntrWait: true (and the flags cleared)
/// if one of the awaited interrupts was flagged by the game's handler.
pub(super) fn take_intr_flags(bus: &mut Bus, mask: u16) -> bool {
    let flags = bus.read16(BIOS_IF, NonSeq);
    if flags & mask == 0 {
        return false;
    }
    bus.write16(BIOS_IF, flags & !mask, NonSeq);
    true
}

// ── System ────────────────────────────────────────────────────────────────

/// SoftReset: clears the top of IWRAM (stacks, IRQ handler address) and
/// restarts the game, from ROM or, if the byte at `0x03007FFA` is set, from
/// EWRAM (multiboot games).
fn soft_reset(cpu: &mut Cpu, bus: &mut Bus) {
    let from_ram = bus.read8(0x0300_7FFA, NonSeq) != 0;
    for addr in (0x0300_7E00..0x0300_8000).step_by(4) {
        bus.write32(addr, 0, Seq);
    }
    *cpu = Cpu::new_skip_bios(bus);
    if from_ram {
        cpu.jump(bus, 0x0200_0000);
    }
}

// ── Maths ─────────────────────────────────────────────────────────────────

/// ArcTan: the BIOS's polynomial. `tan` is 1.14 fixed point; the result is
/// the angle with 0x4000 = 90°.
fn arctan(tan: i32) -> i32 {
    let a = -(tan.wrapping_mul(tan) >> 14);
    let mut b = (0xA9i32.wrapping_mul(a) >> 14) + 0x390;
    for c in [0x91C, 0xFB6, 0x16AA, 0x2081, 0x3651, 0xA2F9] {
        b = (b.wrapping_mul(a) >> 14) + c;
    }
    tan.wrapping_mul(b) >> 16
}

/// ArcTan2: the angle of (x, y), 0x0000–0xFFFF for a full turn.
fn arctan2(x: i32, y: i32) -> i32 {
    let tan = |n: i32, d: i32| arctan(n.wrapping_shl(14).wrapping_div(d));
    if y == 0 {
        return if x >= 0 { 0 } else { 0x8000 };
    }
    if x == 0 {
        return if y >= 0 { 0x4000 } else { 0xC000 };
    }
    if y >= 0 {
        if x >= 0 {
            if x >= y {
                return tan(y, x);
            }
        } else if -x >= y {
            return tan(y, x) + 0x8000;
        }
        0x4000 - tan(x, y)
    } else {
        if x <= 0 {
            if -x > -y {
                return tan(y, x) + 0x8000;
            }
        } else if x >= -y {
            return tan(y, x) + 0x1_0000;
        }
        0xC000 - tan(x, y)
    }
}

/// Sine in 2.14 fixed point for a 256-step full turn, as the BIOS's table.
fn sin_q14(step: u8) -> i32 {
    ((f64::from(step) * TAU / 256.0).sin() * 16384.0).round() as i32
}

fn cos_q14(step: u8) -> i32 {
    sin_q14(step.wrapping_add(64))
}

/// The rotation/scaling matrix (pa, pb, pc, pd) in 8.8 fixed point, from
/// scales in 8.8 and a 16-bit angle (only its top byte counts).
fn affine_matrix(sx: i32, sy: i32, angle: u16) -> [i32; 4] {
    let step = (angle >> 8) as u8;
    let (sin, cos) = (sin_q14(step), cos_q14(step));
    [
        (sx * cos) >> 14,
        -(sx * sin) >> 14,
        (sy * sin) >> 14,
        (sy * cos) >> 14,
    ]
}

/// BgAffineSet: per entry, from origin, screen centre, scales and angle, the
/// background's matrix and start point.
fn bg_affine_set(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32) {
    for _ in 0..count {
        let origin_x = bus.read32(src, NonSeq) as i32; // 19.8
        let origin_y = bus.read32(src + 4, Seq) as i32;
        let center_x = i32::from(bus.read16(src + 8, Seq) as i16);
        let center_y = i32::from(bus.read16(src + 10, Seq) as i16);
        let sx = i32::from(bus.read16(src + 12, Seq) as i16);
        let sy = i32::from(bus.read16(src + 14, Seq) as i16);
        let angle = bus.read16(src + 16, Seq);
        src += 20;

        let [pa, pb, pc, pd] = affine_matrix(sx, sy, angle);
        let start_x = origin_x - (pa * center_x + pb * center_y);
        let start_y = origin_y - (pc * center_x + pd * center_y);
        for (i, v) in [pa, pb, pc, pd].into_iter().enumerate() {
            bus.write16(dst + i as u32 * 2, v as u16, Seq);
        }
        bus.write32(dst + 8, start_x as u32, Seq);
        bus.write32(dst + 12, start_y as u32, Seq);
        dst += 16;
    }
}

/// ObjAffineSet: per entry, scales and angle to a sprite matrix. `stride` is
/// 2 for a packed table, 8 to write straight into OAM.
fn obj_affine_set(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32, stride: u32) {
    for _ in 0..count {
        let sx = i32::from(bus.read16(src, NonSeq) as i16);
        let sy = i32::from(bus.read16(src + 2, Seq) as i16);
        let angle = bus.read16(src + 4, Seq);
        src += 8;
        for (i, v) in affine_matrix(sx, sy, angle).into_iter().enumerate() {
            bus.write16(dst + i as u32 * stride, v as u16, Seq);
        }
        dst += 4 * stride;
    }
}

// ── Copying ───────────────────────────────────────────────────────────────

/// CpuSet: r2 bits 0–20 = count, bit 24 = fill (repeat the first unit),
/// bit 26 = 32-bit units (else 16-bit).
fn cpu_set(bus: &mut Bus, src: u32, dst: u32, control: u32) {
    let count = control & 0x1F_FFFF;
    let fill = control & (1 << 24) != 0;
    if control & (1 << 26) != 0 {
        copy_words(bus, src & !3, dst & !3, count, fill);
    } else {
        let (mut src, mut dst) = (src & !1, dst & !1);
        let first = bus.read16(src, NonSeq);
        for _ in 0..count {
            let value = if fill { first } else { bus.read16(src, Seq) };
            bus.write16(dst, value, Seq);
            dst = dst.wrapping_add(2);
            if !fill {
                src = src.wrapping_add(2);
            }
        }
    }
}

/// CpuFastSet: 32-bit units, in blocks of 8 words (the count rounds up).
fn cpu_fast_set(bus: &mut Bus, src: u32, dst: u32, control: u32) {
    let count = ((control & 0x1F_FFFF) + 7) & !7;
    copy_words(bus, src & !3, dst & !3, count, control & (1 << 24) != 0);
}

fn copy_words(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32, fill: bool) {
    let first = bus.read32(src, NonSeq);
    for _ in 0..count {
        let value = if fill { first } else { bus.read32(src, Seq) };
        bus.write32(dst, value, Seq);
        dst = dst.wrapping_add(4);
        if !fill {
            src = src.wrapping_add(4);
        }
    }
}

/// Writes decompressed bytes in 16-bit units, so the same code serves the
/// WRAM and VRAM variants (VRAM ignores byte writes to sprite memory).
fn write_data(bus: &mut Bus, dst: u32, data: &[u8]) {
    for (i, chunk) in data.chunks(2).enumerate() {
        let addr = dst.wrapping_add(i as u32 * 2);
        let value = match *chunk {
            [lo, hi] => u16::from_le_bytes([lo, hi]),
            // An odd last byte keeps the byte already there.
            [lo] => u16::from_le_bytes([lo, (bus.read16(addr, Seq) >> 8) as u8]),
            _ => unreachable!("chunks(2) yields 1 or 2 bytes"),
        };
        bus.write16(addr, value, Seq);
    }
}

/// The decompressed size from a compression header (bits 8–31).
fn header_size(bus: &mut Bus, src: u32) -> usize {
    (bus.read32(src, NonSeq) >> 8) as usize
}

// ── Decompression ─────────────────────────────────────────────────────────

/// BitUnPack: widens 1/2/4/8-bit units to 1/2/4/8/16/32-bit ones, adding an
/// offset (to zero units too if bit 31 of the offset is set).
fn bit_unpack(bus: &mut Bus, mut src: u32, mut dst: u32, info: u32) {
    let length = u32::from(bus.read16(info, NonSeq));
    let src_width = u32::from(bus.read8(info + 2, Seq));
    let dst_width = u32::from(bus.read8(info + 3, Seq));
    let offset_word = bus.read32(info + 4, Seq);
    let offset = offset_word & 0x7FFF_FFFF;
    let offset_zeros = offset_word >> 31 != 0;
    if !matches!(src_width, 1 | 2 | 4 | 8) || !matches!(dst_width, 1 | 2 | 4 | 8 | 16 | 32) {
        warn_once!("BIOS BitUnPack with unsupported widths {src_width} → {dst_width}; skipped");
        return;
    }
    let src_mask = (1u32 << src_width) - 1;
    let dst_mask = if dst_width == 32 {
        u32::MAX
    } else {
        (1 << dst_width) - 1
    };

    let mut out = 0u32;
    let mut out_bits = 0;
    for _ in 0..length {
        let byte = u32::from(bus.read8(src, Seq));
        src += 1;
        for shift in (0..8).step_by(src_width as usize) {
            let mut value = (byte >> shift) & src_mask;
            if value != 0 || offset_zeros {
                value = value.wrapping_add(offset);
            }
            out |= (value & dst_mask) << out_bits;
            out_bits += dst_width;
            if out_bits == 32 {
                bus.write32(dst, out, Seq);
                dst += 4;
                out = 0;
                out_bits = 0;
            }
        }
    }
}

/// LZ77UnComp: each flag byte covers 8 blocks, MSB first: 0 = one literal
/// byte, 1 = copy 3–18 bytes from 1–4096 bytes back.
fn lz77(bus: &mut Bus, src: u32) -> Vec<u8> {
    let size = header_size(bus, src);
    let mut out = Vec::with_capacity(size);
    let mut s = src + 4;
    while out.len() < size {
        let flags = bus.read8(s, Seq);
        s += 1;
        for block in (0..8).rev() {
            if out.len() >= size {
                break;
            }
            if flags & (1 << block) == 0 {
                out.push(bus.read8(s, Seq));
                s += 1;
                continue;
            }
            let b0 = usize::from(bus.read8(s, Seq));
            let b1 = usize::from(bus.read8(s + 1, Seq));
            s += 2;
            let distance = (((b0 & 0xF) << 8) | b1) + 1;
            let length = (b0 >> 4) + 3;
            for _ in 0..length {
                if out.len() >= size {
                    break;
                }
                let value = if distance <= out.len() {
                    out[out.len() - distance]
                } else {
                    0
                };
                out.push(value);
            }
        }
    }
    out
}

/// RLUnComp: flag bit 7 = a run of 3–130 copies of one byte, otherwise 1–128
/// literal bytes.
fn run_length(bus: &mut Bus, src: u32) -> Vec<u8> {
    let size = header_size(bus, src);
    let mut out = Vec::with_capacity(size);
    let mut s = src + 4;
    while out.len() < size {
        let flag = bus.read8(s, Seq);
        s += 1;
        if flag & 0x80 != 0 {
            let length = usize::from(flag & 0x7F) + 3;
            let value = bus.read8(s, Seq);
            s += 1;
            out.extend(std::iter::repeat_n(value, length));
        } else {
            for _ in 0..=flag {
                out.push(bus.read8(s, Seq));
                s += 1;
            }
        }
    }
    out.truncate(size);
    out
}

/// HuffUnComp: a tree of nodes, then 32-bit words of code bits, MSB first.
/// 4- or 8-bit data units, written out as 32-bit words.
fn huffman(bus: &mut Bus, src: u32, mut dst: u32) {
    let header = bus.read32(src, NonSeq);
    let bits = header & 0xF;
    if bits != 4 && bits != 8 {
        warn_once!("BIOS HuffUnComp with {bits}-bit data; skipped");
        return;
    }
    let size = header >> 8;
    let tree_size = u32::from(bus.read8(src + 4, Seq));
    let root = src + 5;
    let mut data = src + 4 + (tree_size + 1) * 2;

    let mut out = 0u32;
    let mut out_bits = 0;
    let mut written = 0;
    let mut node_addr = root;
    let mut node = bus.read8(root, Seq);
    while written < size {
        let word = bus.read32(data, Seq);
        data += 4;
        for b in (0..32).rev() {
            let bit = (word >> b) & 1;
            // Children sit in a pair after the node: offset counts halfwords.
            let child = (node_addr & !1) + u32::from(node & 0x3F) * 2 + 2 + bit;
            let child_is_data = node & if bit == 0 { 0x80 } else { 0x40 } != 0;
            if !child_is_data {
                node_addr = child;
                node = bus.read8(child, Seq);
                continue;
            }
            out |= (u32::from(bus.read8(child, Seq)) & ((1 << bits) - 1)) << out_bits;
            out_bits += bits;
            if out_bits == 32 {
                bus.write32(dst, out, Seq);
                dst += 4;
                written += 4;
                out = 0;
                out_bits = 0;
                if written >= size {
                    return;
                }
            }
            node_addr = root;
            node = bus.read8(root, Seq);
        }
    }
}

/// Diff8bitUnFilter: each byte is the difference from the previous one.
fn diff8(bus: &mut Bus, src: u32) -> Vec<u8> {
    let size = header_size(bus, src);
    let mut value = 0u8;
    (0..size)
        .map(|i| {
            value = value.wrapping_add(bus.read8(src + 4 + i as u32, Seq));
            value
        })
        .collect()
}

/// Diff16bitUnFilter: each halfword is the difference from the previous one.
fn diff16(bus: &mut Bus, src: u32, dst: u32) {
    let size = header_size(bus, src) as u32;
    let mut value = 0u16;
    for i in (0..size).step_by(2) {
        value = value.wrapping_add(bus.read16(src + 4 + i, Seq));
        bus.write16(dst + i, value, Seq);
    }
}

// ── Sound ─────────────────────────────────────────────────────────────────

/// SoundBias: moves the sound bias level to 0x200 (r0 ≠ 0) or 0. The real
/// BIOS ramps it slowly to avoid a click; this sets it at once.
fn sound_bias(bus: &mut Bus, level: u32) {
    let bias = bus.read16(0x0400_0088, NonSeq);
    let target = if level != 0 { 0x200 } else { 0 };
    bus.write16(0x0400_0088, (bias & !0x3FF) | target, NonSeq);
}

/// MidiKey2Freq: the playback frequency of MIDI key `key` (plus `fine`/256)
/// for the sample whose header is at `wave`.
fn midi_key_to_freq(bus: &mut Bus, wave: u32, key: u32, fine: u32) -> u32 {
    let base = f64::from(bus.read32(wave + 4, NonSeq));
    let exponent = (180.0 - f64::from(key) - f64::from(fine) / 256.0) / 12.0;
    (base / 2f64.powf(exponent)) as u32
}

#[cfg(test)]
mod tests;
