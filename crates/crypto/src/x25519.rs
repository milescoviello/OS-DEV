use core::array::from_fn;

/// Sixteen limbs of 16 bits, kept loosely reduced modulo 2^255 - 19. No branch or index depends on a secret.
#[derive(Clone, Copy)]
struct Field([i64; 16]);

const ZERO: Field = Field([0; 16]);
const ONE: Field = small(1);
const A24: Field = Field([0xDB41, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

const fn small(value: i64) -> Field {
    let mut limbs = [0; 16];
    limbs[0] = value;
    Field(limbs)
}

impl Field {
    fn decode(bytes: &[u8; 32]) -> Self {
        let pairs = bytes.as_chunks::<2>().0;
        let mut limbs = from_fn(|i| i64::from(u16::from_le_bytes(pairs[i])));
        limbs[15] &= 0x7FFF;
        Self(limbs)
    }

    fn carry(mut self) -> Self {
        for i in 0..16 {
            let carry = self.0[i] >> 16;
            self.0[i] -= carry << 16;
            if i < 15 {
                self.0[i + 1] += carry;
            } else {
                self.0[0] += 38 * carry;
            }
        }
        self
    }

    fn swap(a: &mut Self, b: &mut Self, yes: i64) {
        let mask = core::hint::black_box(-yes);
        for (x, y) in a.0.iter_mut().zip(&mut b.0) {
            let difference = mask & (*x ^ *y);
            *x ^= difference;
            *y ^= difference;
        }
    }

    fn encode(self) -> [u8; 32] {
        let mut value = self.carry().carry().carry();
        for _ in 0..2 {
            let mut reduced = ZERO;
            let mut borrow = 0;
            for (i, limb) in value.0.into_iter().enumerate() {
                let prime = [0xFFED, 0x7FFF, 0xFFFF][if i == 0 {
                    0
                } else if i == 15 {
                    1
                } else {
                    2
                }];
                let difference = limb - prime - borrow;
                borrow = difference >> 16 & 1;
                reduced.0[i] = if i < 15 { difference & 0xFFFF } else { difference };
            }
            Self::swap(&mut value, &mut reduced, 1 - borrow);
        }
        let mut bytes = [0; 32];
        for (pair, limb) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(value.0) {
            *pair = (limb as u16).to_le_bytes();
        }
        bytes
    }

    fn add(self, other: Self) -> Self {
        Self(from_fn(|i| self.0[i] + other.0[i]))
    }

    fn sub(self, other: Self) -> Self {
        Self(from_fn(|i| self.0[i] - other.0[i]))
    }

    fn mul(self, other: Self) -> Self {
        let mut wide = [0; 32];
        for (i, x) in self.0.iter().enumerate() {
            for (j, y) in other.0.iter().enumerate() {
                wide[i + j] += x * y;
            }
        }
        Self(from_fn(|i| wide[i] + 38 * wide[i + 16])).carry().carry()
    }

    fn square(self) -> Self {
        self.mul(self)
    }

    fn invert(self) -> Self {
        (0..=253).rev().fold(self, |power, bit| {
            let square = power.square();
            if bit == 2 || bit == 4 { square } else { square.mul(self) }
        })
    }
}

pub fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> [u8; 32] {
    let mut scalar = *scalar;
    scalar[0] &= 0xF8;
    scalar[31] = scalar[31] & 0x7F | 0x40;
    let x = Field::decode(point);
    let (mut a, mut b, mut c, mut d) = (ONE, x, ZERO, ONE);
    for i in (0..255).rev() {
        let bit = i64::from(scalar[i >> 3] >> (i & 7) & 1);
        Field::swap(&mut a, &mut b, bit);
        Field::swap(&mut c, &mut d, bit);
        let (sum, difference) = (a.add(c), a.sub(c));
        let (other_sum, other_difference) = (b.add(d), b.sub(d));
        let (sum_square, difference_square) = (sum.square(), difference.square());
        let (left, right) = (other_sum.mul(difference), other_difference.mul(sum));
        let gap = sum_square.sub(difference_square);
        b = left.add(right).square();
        d = left.sub(right).square().mul(x);
        a = sum_square.mul(difference_square);
        c = gap.mul(gap.mul(A24).add(sum_square));
        Field::swap(&mut a, &mut b, bit);
        Field::swap(&mut c, &mut d, bit);
    }
    a.mul(c.invert()).encode()
}

pub fn public_key(secret: &[u8; 32]) -> [u8; 32] {
    x25519(secret, &small_point(9))
}

fn small_point(x: u8) -> [u8; 32] {
    from_fn(|i| if i == 0 { x } else { 0 })
}
