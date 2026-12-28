pub const CARRY: u64 = 1 << 0;
pub const PARITY: u64 = 1 << 2;
pub const ADJUST: u64 = 1 << 4;
pub const ZERO: u64 = 1 << 6;
pub const SIGN: u64 = 1 << 7;
pub const DIRECTION: u64 = 1 << 10;
pub const OVERFLOW: u64 = 1 << 11;
const ALL: u64 = CARRY | PARITY | ADJUST | ZERO | SIGN | OVERFLOW;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sum {
    Add,
    Or,
    AddWithCarry,
    SubtractWithBorrow,
    And,
    Subtract,
    Xor,
    Compare,
}

impl Sum {
    pub const IN_ORDER: [Self; 8] = [
        Self::Add,
        Self::Or,
        Self::AddWithCarry,
        Self::SubtractWithBorrow,
        Self::And,
        Self::Subtract,
        Self::Xor,
        Self::Compare,
    ];
}

pub fn mask(bytes: usize) -> u64 {
    u64::MAX >> (64 - 8 * bytes)
}

fn flag(is_set: bool, flag: u64) -> u64 {
    if is_set { flag } else { 0 }
}

fn of_result(result: u64, bytes: usize) -> u64 {
    let sign = result >> (8 * bytes - 1) & 1 != 0;
    flag(result == 0, ZERO) | flag(sign, SIGN) | flag((result as u8).count_ones().is_multiple_of(2), PARITY)
}

pub fn combine(sum: Sum, a: u64, b: u64, bytes: usize, flags: u64) -> (u64, u64) {
    let (mask, top) = (mask(bytes), 1 << (8 * bytes - 1));
    let (a, b) = (a & mask, b & mask);
    let carry = u128::from(flags & CARRY);
    let (result, new) = match sum {
        Sum::Or => (a | b, 0),
        Sum::And => (a & b, 0),
        Sum::Xor => (a ^ b, 0),
        Sum::Add | Sum::AddWithCarry => {
            let carry = if sum == Sum::Add { 0 } else { carry };
            let whole = u128::from(a) + u128::from(b) + carry;
            let result = whole as u64 & mask;
            let overflows = (a ^ result) & (b ^ result) & top != 0;
            (result, flag(whole > u128::from(mask), CARRY) | flag(overflows, OVERFLOW) | (a ^ b ^ result) & ADJUST)
        }
        Sum::Subtract | Sum::SubtractWithBorrow | Sum::Compare => {
            let borrow = if sum == Sum::SubtractWithBorrow { carry } else { 0 };
            let result = a.wrapping_sub(b).wrapping_sub(borrow as u64) & mask;
            let overflows = (a ^ b) & (a ^ result) & top != 0;
            let borrows = u128::from(b) + borrow > u128::from(a);
            (result, flag(borrows, CARRY) | flag(overflows, OVERFLOW) | (a ^ b ^ result) & ADJUST)
        }
    };
    (result, flags & !ALL | new | of_result(result, bytes))
}

pub fn is_met(condition: u8, flags: u64) -> bool {
    let has = |flag: u64| flags & flag != 0;
    let is_less = has(SIGN) != has(OVERFLOW);
    let result = match condition >> 1 {
        0 => has(OVERFLOW),
        1 => has(CARRY),
        2 => has(ZERO),
        3 => has(CARRY) || has(ZERO),
        4 => has(SIGN),
        5 => has(PARITY),
        6 => is_less,
        _ => is_less || has(ZERO),
    };
    result != (condition & 1 != 0)
}

pub fn sign_extended(value: u64, bytes: usize) -> u64 {
    let unused = 64 - 8 * bytes as u32;
    ((value << unused).cast_signed() >> unused).cast_unsigned()
}
