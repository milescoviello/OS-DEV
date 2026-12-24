use crate::{Invalid, same_tag};

const BLOCK: usize = 64;
const LIMB: u32 = 0x3FF_FFFF;

fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    let mut words = [0; N];
    words.iter_mut().zip(bytes.as_chunks::<4>().0).for_each(|(word, bytes)| *word = u32::from_le_bytes(*bytes));
    words
}

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    for (x, y, z, turn) in [(a, b, d, 16), (c, d, b, 12), (a, b, d, 8), (c, d, b, 7)] {
        s[x] = s[x].wrapping_add(s[y]);
        s[z] = (s[z] ^ s[x]).rotate_left(turn);
    }
}

struct ChaCha20([u32; 16]);

impl ChaCha20 {
    fn new(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> Self {
        let [k0, k1, k2, k3, k4, k5, k6, k7] = words(key);
        let [n0, n1, n2] = words(nonce);
        let [c0, c1, c2, c3] = words(b"expand 32-byte k");
        Self([c0, c1, c2, c3, k0, k1, k2, k3, k4, k5, k6, k7, counter, n0, n1, n2])
    }

    fn next_block(&mut self) -> [u8; BLOCK] {
        let mut s = self.0;
        for _ in 0..10 {
            for i in 0..4 {
                quarter(&mut s, i, 4 + i, 8 + i, 12 + i);
            }
            for i in 0..4 {
                quarter(&mut s, i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4);
            }
        }
        let mut out = [0; BLOCK];
        for ((bytes, word), start) in out.as_chunks_mut::<4>().0.iter_mut().zip(s).zip(self.0) {
            *bytes = word.wrapping_add(start).to_le_bytes();
        }
        self.0[12] = self.0[12].wrapping_add(1);
        out
    }

    fn apply(mut self, data: &mut [u8]) {
        for chunk in data.chunks_mut(BLOCK) {
            chunk.iter_mut().zip(self.next_block()).for_each(|(byte, key)| *byte ^= key);
        }
    }
}

pub fn keystream(out: &mut [u8], key: &[u8; 32], counter: u32, nonce: &[u8; 12]) {
    out.fill(0);
    ChaCha20::new(key, counter, nonce).apply(out);
}

struct Poly1305 {
    r: [u32; 5],
    h: [u32; 5],
    pad: [u32; 4],
}

impl Poly1305 {
    fn new(key: &[u8; 32]) -> Self {
        let [a, b, c, d, pad @ ..] = words::<8>(key);
        let r = [
            a & LIMB,
            (a >> 26 | b << 6) & 0x3FF_FF03,
            (b >> 20 | c << 12) & 0x3FF_C0FF,
            (c >> 14 | d << 18) & 0x3F0_3FFF,
            d >> 8 & 0x00F_FFFF,
        ];
        Self { r, h: [0; 5], pad }
    }

    fn block(&mut self, block: &[u8; 16]) {
        let [a, b, c, d] = words(block);
        let limbs = [a, a >> 26 | b << 6, b >> 20 | c << 12, c >> 14 | d << 18];
        self.h.iter_mut().zip(limbs).for_each(|(h, limb)| *h += limb & LIMB);
        self.h[4] += d >> 8 | 1 << 24;

        let mut wide = [0u64; 5];
        for (i, sum) in wide.iter_mut().enumerate() {
            for (j, &h) in self.h.iter().enumerate() {
                let r = if j <= i { self.r[i - j] } else { self.r[5 + i - j] * 5 };
                *sum += u64::from(h) * u64::from(r);
            }
        }
        let mut carry = 0;
        for (h, sum) in self.h.iter_mut().zip(wide) {
            let sum = sum + carry;
            *h = sum as u32 & LIMB;
            carry = sum >> 26;
        }
        self.h[0] += carry as u32 * 5;
        self.h[1] += self.h[0] >> 26;
        self.h[0] &= LIMB;
    }

    fn padded(&mut self, data: &[u8]) {
        for chunk in data.chunks(16) {
            let mut block = [0; 16];
            block[..chunk.len()].copy_from_slice(chunk);
            self.block(&block);
        }
    }

    fn finish(mut self) -> [u8; 16] {
        for i in 1..5 {
            let carry = self.h[i] >> 26;
            self.h[i] &= LIMB;
            if i < 4 {
                self.h[i + 1] += carry;
            } else {
                self.h[0] += carry * 5;
            }
        }
        self.h[1] += self.h[0] >> 26;
        self.h[0] &= LIMB;

        let mut reduced = [0; 5];
        let mut carry = 5;
        for (out, h) in reduced.iter_mut().zip(self.h) {
            let sum = h + carry;
            *out = sum & LIMB;
            carry = sum >> 26;
        }
        let keep = carry.wrapping_sub(1);
        let [a, b, c, d, e] = core::array::from_fn(|i| u128::from(self.h[i] & keep | reduced[i] & !keep));
        let hash = (a + (b << 26) + (c << 52) + (d << 78)).wrapping_add(e << 104);
        let pad = self.pad.iter().rev().fold(0, |pad, &word| pad << 32 | u128::from(word));
        hash.wrapping_add(pad).to_le_bytes()
    }
}

fn tag(sealed: &[u8], aad: &[u8], key: &[u8; 32], nonce: &[u8; 12]) -> [u8; 16] {
    let mut mac_key = [0; 32];
    keystream(&mut mac_key, key, 0, nonce);
    let mut mac = Poly1305::new(&mac_key);
    mac.padded(aad);
    mac.padded(sealed);
    mac.block(&(u128::from(aad.len() as u64) | u128::from(sealed.len() as u64) << 64).to_le_bytes());
    mac.finish()
}

pub fn seal(data: &mut [u8], aad: &[u8], key: &[u8; 32], nonce: &[u8; 12]) -> [u8; 16] {
    ChaCha20::new(key, 1, nonce).apply(data);
    tag(data, aad, key, nonce)
}

pub fn open(data: &mut [u8], aad: &[u8], key: &[u8; 32], nonce: &[u8; 12], expected: &[u8; 16]) -> Result<(), Invalid> {
    if !same_tag(&tag(data, aad, key, nonce), expected) {
        return Err(Invalid);
    }
    ChaCha20::new(key, 1, nonce).apply(data);
    Ok(())
}
