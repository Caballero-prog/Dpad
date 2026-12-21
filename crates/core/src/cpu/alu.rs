//! The barrel shifter and the adder, shared by ARM and Thumb.
//! Every shift returns the result together with the new carry flag.

/// Logical shift left.
pub fn lsl(value: u32, amount: u32, carry: bool) -> (u32, bool) {
    match amount {
        0 => (value, carry),
        1..=31 => (value << amount, (value >> (32 - amount)) & 1 != 0),
        32 => (0, value & 1 != 0),
        _ => (0, false),
    }
}

/// Logical shift right.
pub fn lsr(value: u32, amount: u32, carry: bool) -> (u32, bool) {
    match amount {
        0 => (value, carry),
        1..=31 => (value >> amount, (value >> (amount - 1)) & 1 != 0),
        32 => (0, value >> 31 != 0),
        _ => (0, false),
    }
}

/// Arithmetic shift right (copies the sign bit in).
pub fn asr(value: u32, amount: u32, carry: bool) -> (u32, bool) {
    match amount {
        0 => (value, carry),
        1..=31 => (
            ((value as i32) >> amount) as u32,
            (value >> (amount - 1)) & 1 != 0,
        ),
        _ => (((value as i32) >> 31) as u32, value >> 31 != 0),
    }
}

/// Rotate right. Amounts of 32 and more wrap; a multiple of 32 leaves the
/// value alone but sets carry from bit 31.
pub fn ror(value: u32, amount: u32, carry: bool) -> (u32, bool) {
    if amount == 0 {
        return (value, carry);
    }
    let result = value.rotate_right(amount & 31);
    (result, result >> 31 != 0)
}

/// Rotate right by one through the carry flag.
pub fn rrx(value: u32, carry: bool) -> (u32, bool) {
    ((u32::from(carry) << 31) | (value >> 1), value & 1 != 0)
}

/// Shift by a 5-bit immediate (`kind`: 0 LSL, 1 LSR, 2 ASR, 3 ROR). An amount
/// of 0 has special meanings: LSR #32, ASR #32 and RRX.
pub fn shift_by_immediate(kind: u32, value: u32, amount: u32, carry: bool) -> (u32, bool) {
    match kind {
        0 => lsl(value, amount, carry),
        1 => lsr(value, if amount == 0 { 32 } else { amount }, carry),
        2 => asr(value, if amount == 0 { 32 } else { amount }, carry),
        _ if amount == 0 => rrx(value, carry),
        _ => ror(value, amount, carry),
    }
}

/// Shift by the bottom byte of a register. An amount of 0 leaves value and
/// carry alone.
pub fn shift_by_register(kind: u32, value: u32, amount: u32, carry: bool) -> (u32, bool) {
    let amount = amount & 0xFF;
    match kind {
        0 => lsl(value, amount, carry),
        1 => lsr(value, amount, carry),
        2 => asr(value, amount, carry),
        _ => ror(value, amount, carry),
    }
}

/// `a + b + carry_in`, returning (result, carry, overflow).
pub fn add(a: u32, b: u32, carry_in: bool) -> (u32, bool, bool) {
    let wide = u64::from(a) + u64::from(b) + u64::from(carry_in);
    let result = wide as u32;
    let overflow = ((a ^ result) & (b ^ result)) >> 31 != 0;
    (result, wide >> 32 != 0, overflow)
}

/// `a - b - !carry_in`, returning (result, carry, overflow). On ARM, carry
/// after a subtraction means "no borrow".
pub fn sub(a: u32, b: u32, carry_in: bool) -> (u32, bool, bool) {
    add(a, !b, carry_in)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_zero_shifts_have_special_meanings() {
        assert_eq!(shift_by_immediate(0, 5, 0, true), (5, true)); // LSL #0: unchanged
        assert_eq!(shift_by_immediate(1, 0x8000_0000, 0, false), (0, true)); // LSR #32
        assert_eq!(
            shift_by_immediate(2, 0x8000_0000, 0, false),
            (0xFFFF_FFFF, true)
        ); // ASR #32
        assert_eq!(
            shift_by_immediate(3, 0x0000_0003, 0, true),
            (0x8000_0001, true)
        ); // RRX
    }

    #[test]
    fn register_shifts_by_large_amounts() {
        assert_eq!(shift_by_register(0, 5, 0, true), (5, true)); // 0: no change
        assert_eq!(shift_by_register(0, 1, 32, false), (0, true)); // LSL 32: carry = bit 0
        assert_eq!(shift_by_register(0, 1, 33, true), (0, false)); // LSL > 32: all gone
        assert_eq!(shift_by_register(1, 0x8000_0000, 32, false), (0, true));
        assert_eq!(
            shift_by_register(2, 0x8000_0000, 100, false),
            (0xFFFF_FFFF, true)
        );
        assert_eq!(
            shift_by_register(3, 0x8000_0001, 32, false),
            (0x8000_0001, true)
        );
        assert_eq!(shift_by_register(0, 1, 0x101, false), (2, false)); // only the bottom byte
    }

    #[test]
    fn subtraction_carry_means_no_borrow() {
        assert_eq!(sub(5, 3, true), (2, true, false));
        assert_eq!(sub(3, 5, true), (0xFFFF_FFFE, false, false));
        assert_eq!(sub(0x8000_0000, 1, true), (0x7FFF_FFFF, true, true));
    }

    #[test]
    fn addition_flags() {
        assert_eq!(add(0xFFFF_FFFF, 1, false), (0, true, false));
        assert_eq!(add(0x7FFF_FFFF, 1, false), (0x8000_0000, false, true));
        assert_eq!(add(1, 1, true), (3, false, false));
    }
}
