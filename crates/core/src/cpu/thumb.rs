//! The 16-bit Thumb instruction set: 19 formats (GBATEK, "THUMB Instruction
//! Set"). Most are short forms of ARM instructions, limited to r0–r7. While a
//! Thumb instruction executes, PC reads as its address + 4.
//!
//! Timing follows the ARM rules (see `arm.rs`): data accesses first N then S,
//! one internal cycle for loads and register-specified shifts, and a pipeline
//! refill whenever PC is written.

use super::{Cpu, FLAG_C, FLAG_V, alu, multiply_cycles, read32_rotated};
use crate::bus::Bus;
use crate::waitstates::Access::{NonSeq, Seq};

/// A 3-bit low register number at bit `shift`.
fn low_reg(op: u32, shift: u32) -> usize {
    ((op >> shift) & 7) as usize
}

/// Sign-extends the low `bits` bits of `value`.
fn sign_extend(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    ((value << shift) as i32 >> shift) as u32
}

impl Cpu {
    pub(super) fn execute_thumb(&mut self, bus: &mut Bus, op: u16) {
        let op = u32::from(op);
        match op >> 13 {
            0b000 if (op >> 11) & 3 == 3 => self.thumb_add_subtract(op), // 2
            0b000 => self.thumb_move_shifted(op),                        // 1
            0b001 => self.thumb_immediate(op),                           // 3
            0b010 => match op >> 10 {
                0b010000 => self.thumb_alu(bus, op),                         // 4
                0b010001 => self.thumb_high_registers(bus, op),              // 5
                0b010010 | 0b010011 => self.thumb_pc_relative_load(bus, op), // 6
                _ if op & (1 << 9) == 0 => self.thumb_register_offset(bus, op), // 7
                _ => self.thumb_sign_extended(bus, op),                      // 8
            },
            0b011 => self.thumb_immediate_offset(bus, op), // 9
            0b100 if op & (1 << 12) == 0 => self.thumb_halfword(bus, op), // 10
            0b100 => self.thumb_sp_relative(bus, op),      // 11
            0b101 if op & (1 << 12) == 0 => self.thumb_load_address(op), // 12
            0b101 if (op >> 8) & 0xF == 0 => self.thumb_adjust_sp(op), // 13
            0b101 if (op >> 9) & 3 == 0b10 => self.thumb_push_pop(bus, op), // 14
            0b110 if op & (1 << 12) == 0 => self.thumb_multiple(bus, op), // 15
            0b110 => match (op >> 8) & 0xF {
                0xF => self.software_interrupt(bus, op & 0xFF), // 17
                0xE => self.thumb_undefined(op),
                cond => self.thumb_conditional_branch(bus, op, cond), // 16
            },
            _ => match (op >> 11) & 3 {
                0b00 => self.thumb_branch(bus, op),             // 18
                0b10 => self.thumb_long_branch_first(op),       // 19, first half
                0b11 => self.thumb_long_branch_second(bus, op), // 19, second half
                _ => self.thumb_undefined(op),                  // BLX: ARMv5 only
            },
        }
    }

    fn thumb_undefined(&mut self, op: u32) {
        let addr = self.regs[15].wrapping_sub(4);
        warn_once!("undefined Thumb instruction {op:#06X} at {addr:#010X} skipped");
    }

    /// Format 1: LSL / LSR / ASR by a 5-bit immediate. Sets N, Z, C.
    fn thumb_move_shifted(&mut self, op: u32) {
        let kind = (op >> 11) & 3;
        let amount = (op >> 6) & 0x1F;
        let (result, carry) =
            alu::shift_by_immediate(kind, self.regs[low_reg(op, 3)], amount, self.flag(FLAG_C));
        self.regs[low_reg(op, 0)] = result;
        self.set_nz(result);
        self.set_flag(FLAG_C, carry);
    }

    /// Format 2: ADD / SUB with a register or a 3-bit immediate. Sets NZCV.
    fn thumb_add_subtract(&mut self, op: u32) {
        let field = (op >> 6) & 7;
        let operand = if op & (1 << 10) != 0 {
            field
        } else {
            self.regs[field as usize]
        };
        let a = self.regs[low_reg(op, 3)];
        let (result, c, v) = if op & (1 << 9) != 0 {
            alu::sub(a, operand, true)
        } else {
            alu::add(a, operand, false)
        };
        self.set_nzcv(result, c, v);
        self.regs[low_reg(op, 0)] = result;
    }

    /// Format 3: MOV / CMP / ADD / SUB with an 8-bit immediate. Always sets flags.
    fn thumb_immediate(&mut self, op: u32) {
        let rd = low_reg(op, 8);
        let imm = op & 0xFF;
        let a = self.regs[rd];
        match (op >> 11) & 3 {
            0 => {
                // MOV: N and Z only.
                self.regs[rd] = imm;
                self.set_nz(imm);
            }
            1 => {
                let (r, c, v) = alu::sub(a, imm, true); // CMP
                self.set_nzcv(r, c, v);
            }
            2 => {
                let (r, c, v) = alu::add(a, imm, false); // ADD
                self.set_nzcv(r, c, v);
                self.regs[rd] = r;
            }
            _ => {
                let (r, c, v) = alu::sub(a, imm, true); // SUB
                self.set_nzcv(r, c, v);
                self.regs[rd] = r;
            }
        }
    }

    /// Format 4: register-to-register ALU operations. All set flags.
    fn thumb_alu(&mut self, bus: &mut Bus, op: u32) {
        let rd = low_reg(op, 0);
        let a = self.regs[rd];
        let b = self.regs[low_reg(op, 3)];
        let carry = self.flag(FLAG_C);
        let v = self.flag(FLAG_V);

        // Logical results keep C and V; shifts set C; arithmetic sets C and V.
        let mut shift = |kind: u32| {
            bus.idle(1); // shift by register: one internal cycle
            self.data_access_done();
            alu::shift_by_register(kind, a, b, carry)
        };
        let (result, c, v, writes) = match (op >> 6) & 0xF {
            0x0 => (a & b, carry, v, true), // AND
            0x1 => (a ^ b, carry, v, true), // EOR
            0x2 => {
                let (r, c) = shift(0); // LSL
                (r, c, v, true)
            }
            0x3 => {
                let (r, c) = shift(1); // LSR
                (r, c, v, true)
            }
            0x4 => {
                let (r, c) = shift(2); // ASR
                (r, c, v, true)
            }
            0x5 => with(alu::add(a, b, carry), true), // ADC
            0x6 => with(alu::sub(a, b, carry), true), // SBC
            0x7 => {
                let (r, c) = shift(3); // ROR
                (r, c, v, true)
            }
            0x8 => (a & b, carry, v, false),           // TST
            0x9 => with(alu::sub(0, b, true), true),   // NEG
            0xA => with(alu::sub(a, b, true), false),  // CMP
            0xB => with(alu::add(a, b, false), false), // CMN
            0xC => (a | b, carry, v, true),            // ORR
            0xD => {
                // MUL: rd = rs × rd. C is left as it was (real hardware
                // sets it to a meaningless value).
                bus.idle(multiply_cycles(a, true));
                self.data_access_done();
                (a.wrapping_mul(b), carry, v, true)
            }
            0xE => (a & !b, carry, v, true), // BIC
            _ => (!b, carry, v, true),       // MVN
        };
        self.set_nzcv(result, c, v);
        if writes {
            self.regs[rd] = result;
        }
    }

    /// Format 5: ADD / CMP / MOV with r8–r15, and BX. Only CMP sets flags.
    fn thumb_high_registers(&mut self, bus: &mut Bus, op: u32) {
        // H1 and H2 add 8 to the destination and source register numbers.
        let rd = ((op & 7) | ((op >> 4) & 8)) as usize;
        let rs = ((op >> 3) & 0xF) as usize;
        let value = self.regs[rs];
        match (op >> 8) & 3 {
            0 => {
                let sum = self.regs[rd].wrapping_add(value); // ADD
                self.set_reg(bus, rd, sum);
            }
            1 => {
                let (r, c, v) = alu::sub(self.regs[rd], value, true); // CMP
                self.set_nzcv(r, c, v);
            }
            2 => self.set_reg(bus, rd, value),     // MOV
            _ => self.branch_exchange(bus, value), // BX
        }
    }

    /// Format 6: LDR rd, [PC, #imm×4]. PC reads with bit 1 cleared.
    fn thumb_pc_relative_load(&mut self, bus: &mut Bus, op: u32) {
        let addr = (self.regs[15] & !2).wrapping_add((op & 0xFF) << 2);
        let value = bus.read32(addr, NonSeq);
        self.load_done(bus);
        self.regs[low_reg(op, 8)] = value;
    }

    /// Format 7: STR / STRB / LDR / LDRB with a register offset.
    fn thumb_register_offset(&mut self, bus: &mut Bus, op: u32) {
        let addr = self.regs[low_reg(op, 3)].wrapping_add(self.regs[low_reg(op, 6)]);
        let rd = low_reg(op, 0);
        let byte = op & (1 << 10) != 0;
        if op & (1 << 11) != 0 {
            let value = if byte {
                u32::from(bus.read8(addr, NonSeq))
            } else {
                read32_rotated(bus, addr, NonSeq)
            };
            self.load_done(bus);
            self.regs[rd] = value;
        } else {
            if byte {
                bus.write8(addr, self.regs[rd] as u8, NonSeq);
            } else {
                bus.write32(addr, self.regs[rd], NonSeq);
            }
            self.data_access_done();
        }
    }

    /// Format 8: STRH / LDSB / LDRH / LDSH with a register offset.
    fn thumb_sign_extended(&mut self, bus: &mut Bus, op: u32) {
        let addr = self.regs[low_reg(op, 3)].wrapping_add(self.regs[low_reg(op, 6)]);
        let rd = low_reg(op, 0);
        let value = match (op >> 10) & 3 {
            0 => {
                bus.write16(addr, self.regs[rd] as u16, NonSeq); // STRH
                self.data_access_done();
                return;
            }
            1 => bus.read8(addr, NonSeq) as i8 as u32, // LDSB
            // LDRH: a misaligned halfword comes back rotated.
            2 => u32::from(bus.read16(addr, NonSeq)).rotate_right((addr & 1) * 8),
            // LDSH: a misaligned address loads a sign-extended byte instead.
            _ if addr & 1 != 0 => bus.read8(addr, NonSeq) as i8 as u32,
            _ => bus.read16(addr, NonSeq) as i16 as u32,
        };
        self.load_done(bus);
        self.regs[rd] = value;
    }

    /// Format 9: STR / LDR (offset × 4) and STRB / LDRB (offset × 1) with a
    /// 5-bit immediate offset.
    fn thumb_immediate_offset(&mut self, bus: &mut Bus, op: u32) {
        let byte = op & (1 << 12) != 0;
        let offset = (op >> 6) & 0x1F;
        let addr = self.regs[low_reg(op, 3)].wrapping_add(if byte { offset } else { offset << 2 });
        let rd = low_reg(op, 0);
        if op & (1 << 11) != 0 {
            let value = if byte {
                u32::from(bus.read8(addr, NonSeq))
            } else {
                read32_rotated(bus, addr, NonSeq)
            };
            self.load_done(bus);
            self.regs[rd] = value;
        } else {
            if byte {
                bus.write8(addr, self.regs[rd] as u8, NonSeq);
            } else {
                bus.write32(addr, self.regs[rd], NonSeq);
            }
            self.data_access_done();
        }
    }

    /// Format 10: STRH / LDRH with a 5-bit immediate offset × 2.
    fn thumb_halfword(&mut self, bus: &mut Bus, op: u32) {
        let addr = self.regs[low_reg(op, 3)].wrapping_add(((op >> 6) & 0x1F) << 1);
        let rd = low_reg(op, 0);
        if op & (1 << 11) != 0 {
            let value = u32::from(bus.read16(addr, NonSeq)).rotate_right((addr & 1) * 8);
            self.load_done(bus);
            self.regs[rd] = value;
        } else {
            bus.write16(addr, self.regs[rd] as u16, NonSeq);
            self.data_access_done();
        }
    }

    /// Format 11: STR / LDR rd, [SP, #imm×4].
    fn thumb_sp_relative(&mut self, bus: &mut Bus, op: u32) {
        let addr = self.regs[13].wrapping_add((op & 0xFF) << 2);
        let rd = low_reg(op, 8);
        if op & (1 << 11) != 0 {
            let value = read32_rotated(bus, addr, NonSeq);
            self.load_done(bus);
            self.regs[rd] = value;
        } else {
            bus.write32(addr, self.regs[rd], NonSeq);
            self.data_access_done();
        }
    }

    /// Format 12: ADD rd, PC/SP, #imm×4 ("load address"). PC reads with bit 1
    /// cleared, so the result is word-aligned.
    fn thumb_load_address(&mut self, op: u32) {
        let offset = (op & 0xFF) << 2;
        let base = if op & (1 << 11) != 0 {
            self.regs[13]
        } else {
            self.regs[15] & !2
        };
        self.regs[low_reg(op, 8)] = base.wrapping_add(offset);
    }

    /// Format 13: ADD SP, #±imm×4.
    fn thumb_adjust_sp(&mut self, op: u32) {
        let offset = (op & 0x7F) << 2;
        self.regs[13] = if op & (1 << 7) != 0 {
            self.regs[13].wrapping_sub(offset)
        } else {
            self.regs[13].wrapping_add(offset)
        };
    }

    /// Format 14: PUSH {list, LR} / POP {list, PC}.
    fn thumb_push_pop(&mut self, bus: &mut Bus, op: u32) {
        let pop = op & (1 << 11) != 0;
        let extra = op & (1 << 8) != 0; // LR for PUSH, PC for POP
        let mut list = op & 0xFF;
        if extra {
            list |= if pop { 1 << 15 } else { 1 << 14 };
        }
        if pop {
            // LDMIA sp!
            self.thumb_load_multiple(bus, 13, list);
        } else {
            // STMDB sp!: same as storing upwards from SP − size.
            let span = if list == 0 {
                0x40
            } else {
                list.count_ones() * 4
            };
            let start = self.regs[13].wrapping_sub(span);
            self.thumb_store_multiple(bus, 13, list, start, start);
        }
    }

    /// Format 15: STMIA / LDMIA rb!, {list}.
    fn thumb_multiple(&mut self, bus: &mut Bus, op: u32) {
        let rb = low_reg(op, 8);
        let list = op & 0xFF;
        if op & (1 << 11) != 0 {
            self.thumb_load_multiple(bus, rb, list);
        } else {
            let base = self.regs[rb];
            let span = if list == 0 {
                0x40
            } else {
                list.count_ones() * 4
            };
            self.thumb_store_multiple(bus, rb, list, base, base.wrapping_add(span));
        }
    }

    /// LDMIA rb!, {list}: loads upwards from rb. Shared by POP and format 15.
    /// An empty list loads PC and moves rb by 0x40 (ARMv4 quirk). If rb is in
    /// the list, the loaded value wins over the write-back.
    fn thumb_load_multiple(&mut self, bus: &mut Bus, rb: usize, list: u32) {
        let base = self.regs[rb];
        let (list, span) = if list == 0 {
            (1 << 15, 0x40)
        } else {
            (list, list.count_ones() * 4)
        };
        self.regs[rb] = base.wrapping_add(span); // a loaded rb overwrites this

        let mut addr = base;
        let mut access = NonSeq;
        let mut pc_value = None;
        for r in (0..16).filter(|r| list & (1 << r) != 0) {
            let value = bus.read32(addr, access);
            access = Seq;
            if r == 15 {
                pc_value = Some(value);
            } else {
                self.regs[r] = value;
            }
            addr = addr.wrapping_add(4);
        }
        self.load_done(bus);
        if let Some(target) = pc_value {
            // ARMv4: POP {pc} stays in Thumb (bit 0 is ignored).
            self.jump(bus, target);
        }
    }

    /// STMIA-style store of `list` upwards from `start`; `rb` ends as
    /// `new_base`. An empty list stores PC (address + 6) and moves the base by
    /// 0x40 (ARMv4 quirk). A base in the list stores its old value if it's the
    /// first register stored, otherwise the new one.
    fn thumb_store_multiple(
        &mut self,
        bus: &mut Bus,
        rb: usize,
        list: u32,
        start: u32,
        new_base: u32,
    ) {
        let list = if list == 0 { 1 << 15 } else { list };
        let first = list.trailing_zeros() as usize;
        let mut addr = start;
        let mut access = NonSeq;
        for r in (0..16).filter(|r| list & (1 << r) != 0) {
            let value = match r {
                15 => self.regs[15].wrapping_add(2), // address + 6
                _ if r == rb && r != first => new_base,
                _ => self.regs[r],
            };
            bus.write32(addr, value, access);
            access = Seq;
            addr = addr.wrapping_add(4);
        }
        self.data_access_done();
        self.regs[rb] = new_base;
    }

    /// Format 16: B<cond> with a signed 8-bit halfword offset.
    fn thumb_conditional_branch(&mut self, bus: &mut Bus, op: u32, cond: u32) {
        if self.condition_passed(cond) {
            let target = self.regs[15].wrapping_add(sign_extend(op & 0xFF, 8) << 1);
            self.jump(bus, target);
        }
    }

    /// Format 18: B with a signed 11-bit halfword offset.
    fn thumb_branch(&mut self, bus: &mut Bus, op: u32) {
        let target = self.regs[15].wrapping_add(sign_extend(op & 0x7FF, 11) << 1);
        self.jump(bus, target);
    }

    /// Format 19, first half of BL: LR = PC + (upper 11 bits of the offset << 12).
    fn thumb_long_branch_first(&mut self, op: u32) {
        self.regs[14] = self.regs[15].wrapping_add(sign_extend(op & 0x7FF, 11) << 12);
    }

    /// Format 19, second half of BL: jump to LR + (lower 11 bits << 1); LR
    /// becomes the return address with bit 0 set (Thumb).
    fn thumb_long_branch_second(&mut self, bus: &mut Bus, op: u32) {
        let next = self.regs[15].wrapping_sub(2);
        let target = self.regs[14].wrapping_add((op & 0x7FF) << 1);
        self.regs[14] = next | 1;
        self.jump(bus, target);
    }

    /// A load's internal cycle; after it the bus has moved away from the code.
    fn load_done(&mut self, bus: &mut Bus) {
        bus.idle(1);
        self.data_access_done();
    }
}

fn with((result, carry, overflow): (u32, bool, bool), writes: bool) -> (u32, bool, bool, bool) {
    (result, carry, overflow, writes)
}
