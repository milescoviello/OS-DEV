use crate::aes::{Aes128, BLOCK};
use crate::{Invalid, same_tag};

const REDUCTION: u128 = 0xE1 << 120;

fn multiply(x: u128, h: u128) -> u128 {
    let (mut product, mut v) = (0, h);
    for i in (0..128).rev() {
        product ^= v & ((x >> i) & 1).wrapping_neg();
        v = (v >> 1) ^ (REDUCTION & (v & 1).wrapping_neg());
    }
    product
}

fn absorb(mut hash: u128, h: u128, data: &[u8]) -> u128 {
    for chunk in data.chunks(BLOCK) {
        let mut block = [0; BLOCK];
        block[..chunk.len()].copy_from_slice(chunk);
        hash = multiply(hash ^ u128::from_be_bytes(block), h);
    }
    hash
}

pub struct Gcm(Aes128);

impl Gcm {
    pub fn new(key: &[u8; 16]) -> Self {
        Self(Aes128::new(key))
    }

    fn apply(&self, data: &mut [u8], nonce: &[u8; 12]) {
        let start = u32::from_be_bytes([0, 0, 0, 2]);
        for (chunk, counter) in data.chunks_mut(BLOCK).zip((0..).map(|n| start.wrapping_add(n))) {
            let mut stream = counter_block(nonce, counter);
            self.0.encrypt(&mut stream);
            chunk.iter_mut().zip(stream).for_each(|(byte, key)| *byte ^= key);
        }
    }

    fn tag(&self, sealed: &[u8], aad: &[u8], nonce: &[u8; 12]) -> [u8; 16] {
        let mut h = [0; BLOCK];
        self.0.encrypt(&mut h);
        let h = u128::from_be_bytes(h);
        let lengths = u128::from(aad.len() as u64 * 8) << 64 | u128::from(sealed.len() as u64 * 8);
        let hash = multiply(absorb(absorb(0, h, aad), h, sealed) ^ lengths, h);
        let mut mask = counter_block(nonce, 1);
        self.0.encrypt(&mut mask);
        (hash ^ u128::from_be_bytes(mask)).to_be_bytes()
    }

    pub fn seal(&self, data: &mut [u8], aad: &[u8], nonce: &[u8; 12]) -> [u8; 16] {
        self.apply(data, nonce);
        self.tag(data, aad, nonce)
    }

    pub fn open(&self, data: &mut [u8], aad: &[u8], nonce: &[u8; 12], tag: &[u8; 16]) -> Result<(), Invalid> {
        if !same_tag(&self.tag(data, aad, nonce), tag) {
            return Err(Invalid);
        }
        self.apply(data, nonce);
        Ok(())
    }
}

fn counter_block(nonce: &[u8; 12], counter: u32) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    block[..12].copy_from_slice(nonce);
    block[12..].copy_from_slice(&counter.to_be_bytes());
    block
}
