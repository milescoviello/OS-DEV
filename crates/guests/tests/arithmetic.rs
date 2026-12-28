use std::arch::asm;

use guests::arithmetic::{Sum, combine, is_met, mask};
use testkit::Rng;

const SEEN: u64 = 0x8D5;
const ADJUST: u64 = 1 << 4;

macro_rules! on_this_cpu {
    ($instruction:literal, $a:expr, $b:expr, $carry:expr, $kind:ty, $class:ident, $form:literal) => {{
        let (mut a, flags): ($kind, u64) = ($a as $kind, $carry);
        let left: u64;
        // SAFETY: the instruction only changes this register and the flags.
        unsafe {
            asm!(
                "bt {flags:r}, 0",
                concat!($instruction, " {a:", $form, "}, {b:", $form, "}"),
                "pushfq",
                "pop {flags:r}",
                a = inout($class) a,
                b = in($class) $b as $kind,
                flags = inout(reg) flags => left,
            )
        };
        (a as u64, left)
    }};
}

macro_rules! in_each_size {
    ($instruction:literal, $a:expr, $b:expr, $carry:expr, $bytes:expr) => {
        match $bytes {
            2 => on_this_cpu!($instruction, $a, $b, $carry, u16, reg, "x"),
            4 => on_this_cpu!($instruction, $a, $b, $carry, u32, reg, "e"),
            _ => on_this_cpu!($instruction, $a, $b, $carry, u64, reg, "r"),
        }
    };
}

fn reference(sum: Sum, a: u64, b: u64, carry: u64, bytes: usize) -> (u64, u64) {
    match sum {
        Sum::Add => in_each_size!("add", a, b, carry, bytes),
        Sum::Or => in_each_size!("or", a, b, carry, bytes),
        Sum::AddWithCarry => in_each_size!("adc", a, b, carry, bytes),
        Sum::SubtractWithBorrow => in_each_size!("sbb", a, b, carry, bytes),
        Sum::And => in_each_size!("and", a, b, carry, bytes),
        Sum::Subtract => in_each_size!("sub", a, b, carry, bytes),
        Sum::Xor => in_each_size!("xor", a, b, carry, bytes),
        Sum::Compare => in_each_size!("cmp", a, b, carry, bytes),
    }
}

#[test]
fn sums_and_flags_are_those_of_this_cpu() {
    const EDGES: [u64; 8] = [0, 1, 0x7F, 0x80, 0x7FFF, 0x8000_0000, 0x7FFF_FFFF_FFFF_FFFF, u64::MAX];
    let mut rng = Rng::new(1);
    for round in 0..40_000 {
        let mut number = |at: usize| if round % 3 == 0 { EDGES[((round / 3) >> (3 * at)) % 8] } else { rng.next_u64() };
        let (a, b) = (number(0), number(1));
        let carry = u64::from(round % 2 == 1);
        for sum in Sum::IN_ORDER {
            for bytes in [2, 4, 8] {
                let (result, flags) = combine(sum, a, b, bytes, carry);
                let (real_result, real_flags) = reference(sum, a, b, carry, bytes);
                if sum != Sum::Compare {
                    assert_eq!(result, real_result & mask(bytes), "{sum:?} {a:#x} {b:#x} of {bytes} bytes");
                }
                let is_logic = matches!(sum, Sum::And | Sum::Or | Sum::Xor);
                let seen = if is_logic { SEEN & !ADJUST } else { SEEN };
                assert_eq!(flags & seen, real_flags & seen, "{sum:?} {a:#x} {b:#x} of {bytes} bytes, carry {carry}");
            }
        }
    }
}

#[test]
fn conditions_follow_the_flags() {
    let (_, flags) = combine(Sum::Compare, 3, 5, 4, 0);
    let met: Vec<u8> = (0..16).filter(|&condition| is_met(condition, flags)).collect();
    assert_eq!(met, [1, 2, 5, 6, 8, 11, 12, 14], "no overflow, below, not equal, below or equal, negative, odd, less");
}
