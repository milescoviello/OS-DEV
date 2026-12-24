use crate::Invalid;

/// An unsigned number of up to `N` 32-bit limbs, least significant first. Only public values go through it, so its
/// running time may depend on them.
#[derive(Clone, Copy)]
pub struct Uint<const N: usize> {
    limbs: [u32; N],
    len: usize,
}

impl<const N: usize> Uint<N> {
    pub const ZERO: Self = Self { limbs: [0; N], len: 0 };

    pub const fn small(value: u32) -> Self {
        let mut limbs = [0; N];
        limbs[0] = value;
        Self { limbs, len: (value != 0) as usize }
    }

    pub fn from_limbs(value: &[u32]) -> Self {
        let mut limbs = [0; N];
        limbs[..value.len()].copy_from_slice(value);
        Self { limbs, len: value.len() }.trimmed()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Invalid> {
        let bytes = &bytes[bytes.iter().take_while(|&&byte| byte == 0).count()..];
        let mut limbs = [0; N];
        if bytes.len() > N * 4 {
            return Err(Invalid);
        }
        for (limb, chunk) in limbs.iter_mut().zip(bytes.rchunks(4)) {
            *limb = chunk.iter().fold(0, |value, &byte| value << 8 | u32::from(byte));
        }
        Ok(Self { limbs, len: bytes.len().div_ceil(4) })
    }

    pub fn write_bytes(&self, out: &mut [u8]) {
        for (i, chunk) in out.rchunks_mut(4).enumerate() {
            let bytes = self.limbs.get(i).copied().unwrap_or(0).to_be_bytes();
            chunk.copy_from_slice(&bytes[4 - chunk.len()..]);
        }
    }

    fn trimmed(mut self) -> Self {
        while self.len > 0 && self.limbs[self.len - 1] == 0 {
            self.len -= 1;
        }
        self
    }

    fn used(&self) -> &[u32] {
        &self.limbs[..self.len]
    }

    pub fn is_zero(&self) -> bool {
        self.len == 0
    }

    pub fn bits(&self) -> usize {
        self.used().last().map_or(0, |top| self.len * 32 - top.leading_zeros() as usize)
    }

    pub fn bit(&self, i: usize) -> bool {
        self.limbs[i / 32] >> (i % 32) & 1 == 1
    }

    fn sub_assign(&mut self, other: &Self) {
        let mut borrow = false;
        for (a, b) in self.limbs[..self.len].iter_mut().zip(other.limbs) {
            let (partial, first) = a.overflowing_sub(b);
            let (value, second) = partial.overflowing_sub(borrow.into());
            (*a, borrow) = (value, first | second);
        }
        *self = self.trimmed();
    }

    fn add_assign(&mut self, other: &Self) {
        let mut carry = 0;
        self.len = N.min(self.len.max(other.len) + 1);
        for (a, b) in self.limbs[..self.len].iter_mut().zip(other.limbs) {
            let sum = u64::from(*a) + u64::from(b) + carry;
            *a = sum as u32;
            carry = sum >> 32;
        }
        *self = self.trimmed();
    }

    fn double_plus(&mut self, bit: bool) {
        let mut carry = bit.into();
        self.len = N.min(self.len + 1);
        for limb in &mut self.limbs[..self.len] {
            let next = *limb >> 31;
            *limb = *limb << 1 | carry;
            carry = next;
        }
        *self = self.trimmed();
    }

    fn product(&self, other: &Self) -> Self {
        let mut out = Self::ZERO;
        for (i, a) in self.used().iter().enumerate() {
            let mut carry = 0;
            let (row, above) = out.limbs[i..].split_at_mut(other.len);
            for (limb, b) in row.iter_mut().zip(other.used()) {
                let sum = u64::from(*limb) + u64::from(*a) * u64::from(*b) + carry;
                *limb = sum as u32;
                carry = sum >> 32;
            }
            if let Some(top) = above.first_mut() {
                *top = carry as u32;
            }
        }
        out.len = N.min(self.len + other.len);
        out.trimmed()
    }

    fn shifted_down(&self, limbs: usize) -> Self {
        Self::from_limbs(self.used().get(limbs..).unwrap_or(&[]))
    }

    fn lowest(&self, limbs: usize) -> Self {
        Self::from_limbs(&self.used()[..self.len.min(limbs)])
    }
}

impl<const N: usize> PartialEq for Uint<N> {
    fn eq(&self, other: &Self) -> bool {
        self.used() == other.used()
    }
}

impl<const N: usize> PartialOrd for Uint<N> {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        let same_len = || self.used().iter().rev().cmp(other.used().iter().rev());
        Some(self.len.cmp(&other.len).then_with(same_len))
    }
}

/// Arithmetic modulo a public number, with Barrett reduction. `N` is at least twice the modulus plus two limbs.
pub struct Modulus<const N: usize> {
    value: Uint<N>,
    reciprocal: Uint<N>,
}

impl<const N: usize> Modulus<N> {
    pub fn new(value: Uint<N>) -> Result<Self, Invalid> {
        if value.is_zero() || 2 * value.len + 2 > N {
            return Err(Invalid);
        }
        let (mut remainder, mut reciprocal) = (Uint::ZERO, Uint::ZERO);
        for bit in (0..=value.len * 64).rev() {
            remainder.double_plus(bit == value.len * 64);
            let fits = remainder >= value;
            if fits {
                remainder.sub_assign(&value);
            }
            reciprocal.double_plus(fits);
        }
        Ok(Self { value, reciprocal })
    }

    pub fn value(&self) -> &Uint<N> {
        &self.value
    }

    pub fn reduce(&self, x: &Uint<N>) -> Uint<N> {
        let k = self.value.len;
        let quotient = x.shifted_down(k - 1).product(&self.reciprocal).shifted_down(k + 1);
        let mut remainder = x.lowest(k + 1);
        let estimate = quotient.product(&self.value).lowest(k + 1);
        if remainder < estimate {
            let mut wrap = Uint::ZERO;
            wrap.limbs[k + 1] = 1;
            wrap.len = k + 2;
            remainder.add_assign(&wrap);
        }
        remainder.sub_assign(&estimate);
        while remainder >= self.value {
            remainder.sub_assign(&self.value);
        }
        remainder
    }

    pub fn mul(&self, a: &Uint<N>, b: &Uint<N>) -> Uint<N> {
        self.reduce(&a.product(b))
    }

    pub fn add(&self, a: &Uint<N>, b: &Uint<N>) -> Uint<N> {
        let mut sum = *a;
        sum.add_assign(b);
        if sum >= self.value {
            sum.sub_assign(&self.value);
        }
        sum
    }

    pub fn sub(&self, a: &Uint<N>, b: &Uint<N>) -> Uint<N> {
        let mut difference = *a;
        if a < b {
            difference.add_assign(&self.value);
        }
        difference.sub_assign(b);
        difference
    }

    pub fn pow(&self, base: &Uint<N>, exponent: &Uint<N>) -> Uint<N> {
        let mut result = self.reduce(&Uint::small(1));
        for i in (0..exponent.bits()).rev() {
            result = self.mul(&result, &result);
            if exponent.bit(i) {
                result = self.mul(&result, base);
            }
        }
        result
    }

    pub fn invert_prime(&self, x: &Uint<N>) -> Uint<N> {
        let mut exponent = self.value;
        exponent.sub_assign(&Uint::small(2));
        self.pow(x, &exponent)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;
    use std::{format, vec};

    use testkit::{Fold, Recording, Rng};

    use super::*;

    type Wide = Uint<260>;

    fn number(hex: &str) -> Wide {
        let hex = format!("{hex:0>width$}", width = hex.len().next_multiple_of(2));
        let bytes: Vec<u8> =
            (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
        Uint::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn matches_the_c() {
        let mut rng = Rng::new(0xB16);
        let mut fold = Fold::default();
        for i in 0..300 {
            let len = 4 + rng.below(if i < 250 { 60 } else { 500 });
            let mut fill = |len: usize| -> Vec<u8> { (0..len).map(|_| rng.byte()).collect() };
            let [mut m, mut a, mut b, e] = [fill(len), fill(len), fill(len), fill(4)];
            m[0] |= 0x80;
            m[len - 1] |= 1;
            a[0] &= 0x7F;
            b[0] &= 0x7F;
            let [m, a, b, e] = [m, a, b, e].map(|bytes| Wide::from_bytes(&bytes).unwrap());
            let m = Modulus::new(m).unwrap();
            for result in [m.mul(&a, &b), m.add(&a, &b), m.sub(&a, &b), m.pow(&a, &e)] {
                let mut out = vec![0; len];
                result.write_bytes(&mut out);
                fold.bytes(&out);
            }
        }
        let mut recording = Recording::open("uint");
        recording.check_fold("numbers", &mut fold);
        recording.finish();
    }

    #[test]
    fn matches_python() {
        for line in include_str!("../../../tests/recorded/uint-python.txt").lines() {
            let numbers: Vec<Wide> = line.split(' ').map(number).collect();
            let [m, a, b, e, product, power] = numbers[..] else { panic!("{line}") };
            let m = Modulus::new(m).unwrap();
            assert!(m.mul(&a, &b) == product, "product: {line}");
            assert!(m.pow(&a, &e) == power, "power: {line}");
        }
    }

    #[test]
    fn a_modulus_without_room_for_its_square_is_refused() {
        assert!(Modulus::new(Uint::<18>::from_limbs(&[1; 8])).is_ok());
        assert!(Modulus::new(Uint::<18>::from_limbs(&[1; 9])).is_err());
        assert!(Modulus::new(Uint::<18>::ZERO).is_err());
    }
}
