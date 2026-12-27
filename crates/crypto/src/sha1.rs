use crate::hash::Blocks;

const START: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0; 80];
    for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *state;
    for (i, word) in w.into_iter().enumerate() {
        let (f, k) = match i {
            0..20 => ((b & c) | (!b & d), 0x5A82_7999),
            20..40 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..60 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6u32),
        };
        let next = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(word);
        (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
    }
    for (sum, value) in state.iter_mut().zip([a, b, c, d, e]) {
        *sum = sum.wrapping_add(value);
    }
}

const BLOCK: usize = 64;
pub const HASH: usize = 20;

#[derive(Clone)]
pub struct Sha1 {
    state: [u32; 5],
    blocks: Blocks<BLOCK>,
}

impl Default for Sha1 {
    fn default() -> Self {
        Self { state: START, blocks: Blocks::new() }
    }
}

impl Sha1 {
    pub fn chain(mut self, data: &[u8]) -> Self {
        self.blocks.update(data, |block| compress(&mut self.state, block));
        self
    }

    pub fn finish(mut self) -> [u8; HASH] {
        self.blocks.finish(8, |block| compress(&mut self.state, block));
        let mut digest = [0; HASH];
        digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state).for_each(|(out, word)| *out = word.to_be_bytes());
        digest
    }
}

pub fn sha1(data: &[u8]) -> [u8; HASH] {
    Sha1::default().chain(data).finish()
}

/// Both hashes have taken in the key already, so many messages with one key cost only two blocks each.
#[derive(Clone)]
pub struct Hmac {
    inner: Sha1,
    outer: Sha1,
}

impl Hmac {
    pub fn new(key: &[u8]) -> Self {
        let mut block = [0; BLOCK];
        if key.len() > BLOCK {
            block[..HASH].copy_from_slice(&sha1(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let start = |mask| Sha1::default().chain(&block.map(|byte| byte ^ mask));
        Self { inner: start(0x36), outer: start(0x5C) }
    }

    pub fn of(&self, parts: &[&[u8]]) -> [u8; HASH] {
        let inner = parts.iter().fold(self.inner.clone(), |hash, part| hash.chain(part));
        self.outer.clone().chain(&inner.finish()).finish()
    }
}

/// PBKDF2. It is slow on purpose, so that guessing passwords is too.
pub fn stretch(password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) {
    let hmac = Hmac::new(password);
    for (chunk, number) in out.chunks_mut(HASH).zip(1_u32..) {
        let mut last = hmac.of(&[salt, &number.to_be_bytes()]);
        let mut all = last;
        for _ in 1..rounds {
            last = hmac.of(&[&last]);
            all.iter_mut().zip(last).for_each(|(sum, byte)| *sum ^= byte);
        }
        chunk.copy_from_slice(&all[..chunk.len()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_becomes_the_key_of_ieee_802_11() {
        let mut key = [0; 32];
        stretch(b"password", b"IEEE", 4096, &mut key);
        assert_eq!(key[..8], 0xF42C_6FC5_2DF0_EBEF_u64.to_be_bytes());
        assert_eq!(key[24..], 0x3AED_762E_9710_A12E_u64.to_be_bytes());
    }

    #[test]
    fn a_message_in_parts_has_the_same_code() {
        let hmac = Hmac::new(b"key");
        let code = hmac.of(&[b"The quick brown fox jumps over the lazy dog"]);
        assert_eq!(code[..4], [0xDE, 0x7C, 0x9B, 0x85], "RFC 2104");
        assert_eq!(hmac.of(&[b"The quick brown fox ", b"", b"jumps over the lazy dog"]), code);
        assert_eq!(Hmac::new(&[7; 100]).of(&[b"x"]), Hmac::new(&sha1(&[7; 100])).of(&[b"x"]));
    }
}
