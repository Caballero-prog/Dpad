//! The 32-bit ARM instruction set.
//!
//! Each handler does the work and charges what the pipeline model doesn't
//! already: data accesses (first non-sequential, then sequential), internal
//! cycles (`bus.idle`), and a pipeline refill when it writes PC. The fetch
//! every instruction makes is done by `Cpu::step`.

use super::{
    Cpu, FLAG_C, FLAG_N, FLAG_T, FLAG_V, FLAG_Z, Mode, alu, multiply_cycles, read32_rotated,
};
use crate::bus::Bus;
use crate::waitstates::Access::{NonSeq, Seq};

fn bit(op: u32, n: u32) -> bool {
    op & (1 << n) != 0
}

/// The 4-bit register number at bit `shift`.
fn reg_at(op: u32, shift: u32) -> usize {
    ((op >> shift) & 0xF) as usize
}

impl Cpu {
    pub(super) fn execute_arm(&mut self, bus: &mut Bus, op: u32) {
        match (op >> 25) & 7 {
            0b000 => {
                if op & 0x0FFF_FFF0 == 0x012F_FF10 {
                    self.arm_branch_exchange(bus, op);
                } else if op & 0x0FC0_00F0 == 0x0000_0090 {
                    self.arm_multiply(bus, op);
                } else if op & 0x0F80_00F0 == 0x0080_0090 {
                    self.arm_multiply_long(bus, op);
                } else if op & 0x0FB0_0FF0 == 0x0100_0090 {
                    self.arm_swap(bus, op);
                } else if op & 0x0E00_0090 == 0x0000_0090 {
                    self.arm_halfword_transfer(bus, op);
                } else if op & 0x0D90_0000 == 0x0100_0000 {
                    self.arm_psr_transfer(op);
                } else {
                    self.arm_data_processing(bus, op);
                }
            }
            0b001 => {
                if op & 0x0D90_0000 == 0x0100_0000 {
                    self.arm_psr_transfer(op);
                } else {
                    self.arm_data_processing(bus, op);
                }
            }
            0b011 if bit(op, 4) => self.arm_undefined(op),
            0b010 | 0b011 => self.arm_single_transfer(bus, op),
            0b100 => self.arm_block_transfer(bus, op),
            0b101 => self.arm_branch(bus, op),
            0b111 if bit(op, 24) => self.software_interrupt(bus, (op >> 16) & 0xFF),
            // Coprocessor instructions: the GBA has no coprocessor.
            _ => self.arm_undefined(op),
        }
    }

    fn arm_undefined(&mut self, op: u32) {
        let addr = self.regs[15].wrapping_sub(8);
        warn_once!("undefined ARM instruction {op:#010X} at {addr:#010X} skipped");
    }

    /// BX: branch, and switch to Thumb if bit 0 of the target is set.
    fn arm_branch_exchange(&mut self, bus: &mut Bus, op: u32) {
        let target = self.regs[reg_at(op, 0)];
        self.branch_exchange(bus, target);
    }

    /// B / BL: a 24-bit signed word offset from PC.
    fn arm_branch(&mut self, bus: &mut Bus, op: u32) {
        let offset = (((op & 0x00FF_FFFF) << 8) as i32 >> 6) as u32;
        if bit(op, 24) {
            // BL: return to the instruction after this one.
            self.regs[14] = self.regs[15].wrapping_sub(4);
        }
        let target = self.regs[15].wrapping_add(offset);
        self.jump(bus, target);
    }

    /// AND, EOR, SUB, RSB, ADD, ADC, SBC, RSC, TST, TEQ, CMP, CMN, ORR, MOV,
    /// BIC, MVN.
    fn arm_data_processing(&mut self, bus: &mut Bus, op: u32) {
        let opcode = (op >> 21) & 0xF;
        let set_flags = bit(op, 20);
        let rn = reg_at(op, 16);
        let rd = reg_at(op, 12);
        let carry = self.flag(FLAG_C);

        // A shift by a register takes an extra (internal) cycle, during which
        // PC moves on: it then reads as the instruction's address + 12.
        let shift_by_reg = !bit(op, 25) && bit(op, 4);
        let pc_ahead = if shift_by_reg { 4 } else { 0 };
        let read = |cpu: &Cpu, r: usize| {
            if r == 15 {
                cpu.regs[15].wrapping_add(pc_ahead)
            } else {
                cpu.regs[r]
            }
        };

        let (operand, shifter_carry) = if bit(op, 25) {
            // 8-bit immediate rotated right by twice the 4-bit rotate field.
            let rotate = ((op >> 8) & 0xF) * 2;
            let value = (op & 0xFF).rotate_right(rotate);
            (value, if rotate == 0 { carry } else { value >> 31 != 0 })
        } else {
            let value = read(self, reg_at(op, 0));
            let kind = (op >> 5) & 3;
            if shift_by_reg {
                bus.idle(1);
                self.data_access_done();
                let amount = self.regs[reg_at(op, 8)];
                alu::shift_by_register(kind, value, amount, carry)
            } else {
                alu::shift_by_immediate(kind, value, (op >> 7) & 0x1F, carry)
            }
        };
        let a = read(self, rn);
        let v = self.flag(FLAG_V);

        // (result, carry, overflow, writes rd)
        let logic = |result: u32, writes: bool| (result, shifter_carry, v, writes);
        let arith = |(result, c, v): (u32, bool, bool), writes: bool| (result, c, v, writes);
        let (result, c, v, writes) = match opcode {
            0x0 => logic(a & operand, true),                  // AND
            0x1 => logic(a ^ operand, true),                  // EOR
            0x2 => arith(alu::sub(a, operand, true), true),   // SUB
            0x3 => arith(alu::sub(operand, a, true), true),   // RSB
            0x4 => arith(alu::add(a, operand, false), true),  // ADD
            0x5 => arith(alu::add(a, operand, carry), true),  // ADC
            0x6 => arith(alu::sub(a, operand, carry), true),  // SBC
            0x7 => arith(alu::sub(operand, a, carry), true),  // RSC
            0x8 => logic(a & operand, false),                 // TST
            0x9 => logic(a ^ operand, false),                 // TEQ
            0xA => arith(alu::sub(a, operand, true), false),  // CMP
            0xB => arith(alu::add(a, operand, false), false), // CMN
            0xC => logic(a | operand, true),                  // ORR
            0xD => logic(operand, true),                      // MOV
            0xE => logic(a & !operand, true),                 // BIC
            _ => logic(!operand, true),                       // MVN
        };

        if rd == 15 && set_flags {
            // With S, writing PC is an exception return: CPSR = SPSR. (So are
            // the old TSTP/TEQP/CMPP/CMNP forms, which don't write PC.)
            self.restore_cpsr();
        } else if set_flags {
            self.set_nzcv(result, c, v);
        }
        if writes {
            self.set_reg(bus, rd, result);
        }
    }

    /// MRS (read CPSR/SPSR) and MSR (write them).
    fn arm_psr_transfer(&mut self, op: u32) {
        let use_spsr = bit(op, 22);
        if !bit(op, 21) {
            let value = if use_spsr { self.spsr() } else { self.cpsr };
            self.regs[reg_at(op, 12)] = value;
            return;
        }

        let value = if bit(op, 25) {
            (op & 0xFF).rotate_right(((op >> 8) & 0xF) * 2)
        } else {
            self.regs[reg_at(op, 0)]
        };
        // Which bytes to write: flags, status, extension, control.
        let mut mask = 0;
        for (field_bit, bytes) in [
            (19, 0xFF00_0000),
            (18, 0x00FF_0000),
            (17, 0x0000_FF00),
            (16, 0x0000_00FF),
        ] {
            if bit(op, field_bit) {
                mask |= bytes;
            }
        }

        if use_spsr {
            let spsr = self.spsr();
            self.set_spsr((spsr & !mask) | (value & mask));
        } else {
            if self.mode() == Mode::User {
                mask &= 0xFF00_0000; // User mode may only change the flags
            }
            // MSR can't switch between ARM and Thumb.
            let new = (self.cpsr & !mask) | (value & mask);
            self.set_cpsr((new & !FLAG_T) | (self.cpsr & FLAG_T));
        }
    }

    /// MUL / MLA.
    fn arm_multiply(&mut self, bus: &mut Bus, op: u32) {
        let rs = self.regs[reg_at(op, 8)];
        let accumulate = bit(op, 21);
        let mut result = self.regs[reg_at(op, 0)].wrapping_mul(rs);
        if accumulate {
            result = result.wrapping_add(self.regs[reg_at(op, 12)]);
        }
        self.regs[reg_at(op, 16)] = result;
        if bit(op, 20) {
            // C is left as it was (real hardware sets it to a meaningless value).
            self.set_nz(result);
        }
        bus.idle(multiply_cycles(rs, true) + u32::from(accumulate));
        self.data_access_done();
    }

    /// UMULL / UMLAL / SMULL / SMLAL: 64-bit results in two registers.
    fn arm_multiply_long(&mut self, bus: &mut Bus, op: u32) {
        let hi = reg_at(op, 16);
        let lo = reg_at(op, 12);
        let rs = self.regs[reg_at(op, 8)];
        let rm = self.regs[reg_at(op, 0)];
        let signed = bit(op, 22);
        let accumulate = bit(op, 21);

        let mut result = if signed {
            i64::from(rm as i32).wrapping_mul(i64::from(rs as i32)) as u64
        } else {
            u64::from(rm) * u64::from(rs)
        };
        if accumulate {
            let existing = (u64::from(self.regs[hi]) << 32) | u64::from(self.regs[lo]);
            result = result.wrapping_add(existing);
        }
        self.regs[lo] = result as u32;
        self.regs[hi] = (result >> 32) as u32;
        if bit(op, 20) {
            self.set_flag(FLAG_N, result >> 63 != 0);
            self.set_flag(FLAG_Z, result == 0);
        }
        bus.idle(1 + multiply_cycles(rs, signed) + u32::from(accumulate));
        self.data_access_done();
    }

    /// SWP / SWPB: read memory and write a register's value there, in one go.
    fn arm_swap(&mut self, bus: &mut Bus, op: u32) {
        let addr = self.regs[reg_at(op, 16)];
        let source = self.regs[reg_at(op, 0)];
        let loaded = if bit(op, 22) {
            let old = u32::from(bus.read8(addr, NonSeq));
            bus.write8(addr, source as u8, NonSeq);
            old
        } else {
            let old = read32_rotated(bus, addr, NonSeq);
            bus.write32(addr, source, NonSeq);
            old
        };
        bus.idle(1);
        self.data_access_done();
        self.regs[reg_at(op, 12)] = loaded;
    }

    /// LDRH / STRH / LDRSB / LDRSH.
    fn arm_halfword_transfer(&mut self, bus: &mut Bus, op: u32) {
        let pre = bit(op, 24);
        let up = bit(op, 23);
        let writeback = bit(op, 21) || !pre;
        let load = bit(op, 20);
        let rn = reg_at(op, 16);
        let rd = reg_at(op, 12);

        let offset = if bit(op, 22) {
            ((op >> 4) & 0xF0) | (op & 0xF) // 8-bit immediate, split in two
        } else {
            self.regs[reg_at(op, 0)]
        };
        let base = self.regs[rn];
        let moved = if up {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        };
        let addr = if pre { moved } else { base };

        if load {
            let value = match (op >> 5) & 3 {
                // LDRH: a misaligned halfword comes back rotated.
                1 => u32::from(bus.read16(addr, NonSeq)).rotate_right((addr & 1) * 8),
                // LDRSB
                2 => bus.read8(addr, NonSeq) as i8 as u32,
                // LDRSH: a misaligned address loads a sign-extended byte instead.
                _ if addr & 1 != 0 => bus.read8(addr, NonSeq) as i8 as u32,
                _ => bus.read16(addr, NonSeq) as i16 as u32,
            };
            bus.idle(1);
            self.data_access_done();
            if writeback {
                self.regs[rn] = moved; // a load into rn overwrites this
            }
            self.set_reg(bus, rd, value);
        } else {
            // Storing PC stores the instruction's address + 12.
            let value = if rd == 15 {
                self.regs[15].wrapping_add(4)
            } else {
                self.regs[rd]
            };
            if (op >> 5) & 3 == 1 {
                bus.write16(addr, value as u16, NonSeq);
            } else {
                warn_once!(
                    "ARM halfword store form {:#010X} (not on ARMv4) skipped",
                    op
                );
            }
            self.data_access_done();
            if writeback {
                self.regs[rn] = moved;
            }
        }
    }

    /// LDR / STR / LDRB / STRB.
    fn arm_single_transfer(&mut self, bus: &mut Bus, op: u32) {
        let pre = bit(op, 24);
        let up = bit(op, 23);
        let byte = bit(op, 22);
        let writeback = bit(op, 21) || !pre;
        let load = bit(op, 20);
        let rn = reg_at(op, 16);
        let rd = reg_at(op, 12);

        let offset = if bit(op, 25) {
            let kind = (op >> 5) & 3;
            let amount = (op >> 7) & 0x1F;
            alu::shift_by_immediate(kind, self.regs[reg_at(op, 0)], amount, self.flag(FLAG_C)).0
        } else {
            op & 0xFFF
        };
        let base = self.regs[rn];
        let moved = if up {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        };
        let addr = if pre { moved } else { base };

        if load {
            let value = if byte {
                u32::from(bus.read8(addr, NonSeq))
            } else {
                read32_rotated(bus, addr, NonSeq)
            };
            bus.idle(1);
            self.data_access_done();
            if writeback {
                self.regs[rn] = moved; // a load into rn overwrites this
            }
            self.set_reg(bus, rd, value);
        } else {
            let value = if rd == 15 {
                self.regs[15].wrapping_add(4)
            } else {
                self.regs[rd]
            };
            if byte {
                bus.write8(addr, value as u8, NonSeq);
            } else {
                bus.write32(addr, value, NonSeq);
            }
            self.data_access_done();
            if writeback {
                self.regs[rn] = moved;
            }
        }
    }

    /// LDM / STM: load or store a list of registers.
    fn arm_block_transfer(&mut self, bus: &mut Bus, op: u32) {
        let pre = bit(op, 24);
        let up = bit(op, 23);
        let psr_or_user = bit(op, 22);
        let writeback = bit(op, 21);
        let load = bit(op, 20);
        let rn = reg_at(op, 16);
        let mut list = op & 0xFFFF;

        let base = self.regs[rn];
        // An empty list transfers PC only, but moves the base as if all 16
        // registers were transferred (ARMv4 quirk).
        let span = if list == 0 {
            list = 1 << 15;
            0x40
        } else {
            list.count_ones() * 4
        };
        // Registers always go lowest-numbered to the lowest address.
        let lowest = match (pre, up) {
            (false, true) => base,
            (true, true) => base.wrapping_add(4),
            (false, false) => base.wrapping_sub(span).wrapping_add(4),
            (true, false) => base.wrapping_sub(span),
        };
        let new_base = if up {
            base.wrapping_add(span)
        } else {
            base.wrapping_sub(span)
        };
        let loads_pc = load && list & (1 << 15) != 0;
        // The S bit: transfer the User-mode registers, except in an LDM that
        // loads PC, where it means "also restore CPSR from SPSR".
        let user_bank = psr_or_user && !loads_pc;

        let mut addr = lowest;
        let mut access = NonSeq;
        if load {
            if writeback {
                self.regs[rn] = new_base; // a loaded rn overwrites this
            }
            let mut pc_value = None;
            for r in (0..16).filter(|r| list & (1 << r) != 0) {
                let value = bus.read32(addr, access);
                access = Seq;
                if r == 15 {
                    pc_value = Some(value);
                } else if user_bank {
                    self.set_user_reg(r, value);
                } else {
                    self.regs[r] = value;
                }
                addr = addr.wrapping_add(4);
            }
            bus.idle(1);
            self.data_access_done();
            if let Some(target) = pc_value {
                if psr_or_user {
                    self.restore_cpsr();
                }
                self.jump(bus, target);
            }
        } else {
            let first = list.trailing_zeros() as usize;
            for r in (0..16).filter(|r| list & (1 << r) != 0) {
                let mut value = if user_bank {
                    self.user_reg(r)
                } else {
                    self.regs[r]
                };
                if r == 15 {
                    value = value.wrapping_add(4); // address + 12
                }
                // A written-back base stores its new value, unless it's the
                // first register stored.
                if r == rn && writeback && r != first {
                    value = new_base;
                }
                bus.write32(addr, value, access);
                access = Seq;
                addr = addr.wrapping_add(4);
            }
            self.data_access_done();
            if writeback {
                self.regs[rn] = new_base;
            }
        }
    }
}
