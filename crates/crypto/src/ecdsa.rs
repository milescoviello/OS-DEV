use crate::Invalid;
use crate::curves::*;
use crate::der::{INTEGER, Reader, SEQUENCE, without_leading_zeros};
use crate::uint::{Modulus, Uint};

struct Curve<const N: usize> {
    prime: Modulus<N>,
    order: Modulus<N>,
    b: Uint<N>,
    base: Point<N>,
    bytes: usize,
}

/// Jacobian coordinates: x = X/Z^2, y = Y/Z^3, and Z = 0 is the point at infinity.
#[derive(Clone, Copy)]
struct Point<const N: usize> {
    x: Uint<N>,
    y: Uint<N>,
    z: Uint<N>,
}

impl<const N: usize> Point<N> {
    const INFINITY: Self = Self { x: Uint::small(1), y: Uint::small(1), z: Uint::ZERO };

    fn affine(x: Uint<N>, y: Uint<N>) -> Self {
        Self { x, y, z: Uint::small(1) }
    }
}

impl<const N: usize> Curve<N> {
    fn new(prime: &[u32], order: &[u32], b: &[u32], base: [&[u32]; 2]) -> Result<Self, Invalid> {
        Ok(Self {
            prime: Modulus::new(Uint::from_limbs(prime))?,
            order: Modulus::new(Uint::from_limbs(order))?,
            b: Uint::from_limbs(b),
            base: Point::affine(Uint::from_limbs(base[0]), Uint::from_limbs(base[1])),
            bytes: prime.len() * 4,
        })
    }

    fn double(&self, a: &Point<N>) -> Point<N> {
        if a.z.is_zero() {
            return *a;
        }
        let p = &self.prime;
        let twice = |x: &Uint<N>| p.add(x, x);
        let delta = p.mul(&a.z, &a.z);
        let gamma = p.mul(&a.y, &a.y);
        let beta4 = twice(&twice(&p.mul(&a.x, &gamma)));
        let slope = p.mul(&p.sub(&a.x, &delta), &p.add(&a.x, &delta));
        let slope = p.add(&twice(&slope), &slope);
        let x = p.sub(&p.mul(&slope, &slope), &twice(&beta4));
        let sum = p.add(&a.y, &a.z);
        let z = p.sub(&p.sub(&p.mul(&sum, &sum), &gamma), &delta);
        let gamma_squared8 = twice(&twice(&twice(&p.mul(&gamma, &gamma))));
        let y = p.sub(&p.mul(&slope, &p.sub(&beta4, &x)), &gamma_squared8);
        Point { x, y, z }
    }

    fn add(&self, a: &Point<N>, b: &Point<N>) -> Point<N> {
        if a.z.is_zero() {
            return *b;
        }
        if b.z.is_zero() {
            return *a;
        }
        let p = &self.prime;
        let twice = |x: &Uint<N>| p.add(x, x);
        let (az2, bz2) = (p.mul(&a.z, &a.z), p.mul(&b.z, &b.z));
        let (u1, u2) = (p.mul(&a.x, &bz2), p.mul(&b.x, &az2));
        let s1 = p.mul(&a.y, &p.mul(&b.z, &bz2));
        let s2 = p.mul(&b.y, &p.mul(&a.z, &az2));
        if u1 == u2 {
            return if s1 == s2 { self.double(a) } else { Point::INFINITY };
        }
        let h = p.sub(&u2, &u1);
        let h2 = twice(&h);
        let i = p.mul(&h2, &h2);
        let j = p.mul(&h, &i);
        let r = twice(&p.sub(&s2, &s1));
        let v = p.mul(&u1, &i);
        let x = p.sub(&p.sub(&p.mul(&r, &r), &j), &twice(&v));
        let y = p.sub(&p.mul(&r, &p.sub(&v, &x)), &twice(&p.mul(&s1, &j)));
        let sum = p.add(&a.z, &b.z);
        let z = p.mul(&p.sub(&p.sub(&p.mul(&sum, &sum), &az2), &bz2), &h);
        Point { x, y, z }
    }

    fn mul(&self, scalar: &Uint<N>, point: &Point<N>) -> Point<N> {
        (0..scalar.bits()).rev().fold(Point::INFINITY, |sum, i| {
            let sum = self.double(&sum);
            if scalar.bit(i) { self.add(&sum, point) } else { sum }
        })
    }

    fn decode_point(&self, bytes: &[u8]) -> Result<Point<N>, Invalid> {
        let coordinates = bytes.strip_prefix(&[4]).filter(|rest| rest.len() == 2 * self.bytes).ok_or(Invalid)?;
        let (x, y) = coordinates.split_at(self.bytes);
        let (x, y) = (Uint::from_bytes(x)?, Uint::from_bytes(y)?);
        let p = &self.prime;
        if x >= *p.value() || y >= *p.value() {
            return Err(Invalid);
        }
        let cube = p.mul(&p.mul(&x, &x), &x);
        let right = p.add(&p.sub(&cube, &p.mul(&Uint::small(3), &x)), &self.b);
        if p.mul(&y, &y) == right { Ok(Point::affine(x, y)) } else { Err(Invalid) }
    }

    fn verify(&self, key: &[u8], hash: &[u8], r: &[u8], s: &[u8]) -> Result<(), Invalid> {
        let n = &self.order;
        let scalar = |bytes| Uint::from_bytes(bytes).ok().filter(|x| !x.is_zero() && x < n.value()).ok_or(Invalid);
        let (r, s) = (scalar(r)?, scalar(s)?);
        let key = self.decode_point(key)?;
        let inverse = n.invert_prime(&s);
        let from_hash = self.mul(&n.mul(&Uint::from_bytes(hash)?, &inverse), &self.base);
        let from_key = self.mul(&n.mul(&r, &inverse), &key);
        let sum = self.add(&from_hash, &from_key);
        if sum.z.is_zero() {
            return Err(Invalid);
        }
        let z_inverse = self.prime.invert_prime(&sum.z);
        let x = self.prime.mul(&sum.x, &self.prime.mul(&z_inverse, &z_inverse));
        if n.reduce(&x) == r { Ok(()) } else { Err(Invalid) }
    }
}

fn signature_from_der(der: &[u8]) -> Option<[&[u8]; 2]> {
    let mut signature = Reader(Reader(der).value(SEQUENCE, 2)?);
    let mut integer = || {
        (signature.byte()? == INTEGER).then_some(())?;
        let len = signature.byte()?;
        signature.take(len.into()).map(without_leading_zeros)
    };
    Some([integer()?, integer()?])
}

pub fn verify_p256(key: &[u8], hash: &[u8; 32], r: &[u8], s: &[u8]) -> Result<(), Invalid> {
    Curve::<18>::new(&P256_PRIME, &P256_ORDER, &P256_B, [&P256_BASE_X, &P256_BASE_Y])?.verify(key, hash, r, s)
}

pub fn verify_p384(key: &[u8], hash: &[u8; 48], r: &[u8], s: &[u8]) -> Result<(), Invalid> {
    Curve::<26>::new(&P384_PRIME, &P384_ORDER, &P384_B, [&P384_BASE_X, &P384_BASE_Y])?.verify(key, hash, r, s)
}

pub fn verify_p256_der(key: &[u8], hash: &[u8; 32], signature: &[u8]) -> Result<(), Invalid> {
    let [r, s] = signature_from_der(signature).ok_or(Invalid)?;
    verify_p256(key, hash, r, s)
}

pub fn verify_p384_der(key: &[u8], hash: &[u8; 48], signature: &[u8]) -> Result<(), Invalid> {
    let [r, s] = signature_from_der(signature).ok_or(Invalid)?;
    verify_p384(key, hash, r, s)
}
