use crate::hash::Blocks;
use crate::tables::{SHA256_ROUNDS, SHA384_START, SHA512_ROUNDS, SHA512_START};

macro_rules! sha2 {
    ($compress:ident, $word:ty, $rounds:ident, $block:literal, $bytes:literal,
     [$a1:literal $a2:literal $a3:literal], [$e1:literal $e2:literal $e3:literal],
     [$s1:literal $s2:literal $s3:literal], [$t1:literal $t2:literal $t3:literal]) => {
        fn $compress(state: &mut [$word; 8], block: &[u8; $block]) {
            let mut w = [0; $rounds.len()];
            for (word, bytes) in w.iter_mut().zip(block.as_chunks::<$bytes>().0) {
                *word = <$word>::from_be_bytes(*bytes);
            }
            for i in 16..w.len() {
                let (x, y) = (w[i - 15], w[i - 2]);
                let s = x.rotate_right($s1) ^ x.rotate_right($s2) ^ (x >> $s3);
                let t = y.rotate_right($t1) ^ y.rotate_right($t2) ^ (y >> $t3);
                w[i] = w[i - 16].wrapping_add(s).wrapping_add(w[i - 7]).wrapping_add(t);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
            for (k, word) in $rounds.iter().zip(w) {
                let s = e.rotate_right($e1) ^ e.rotate_right($e2) ^ e.rotate_right($e3);
                let choice = (e & f) ^ (!e & g);
                let t = h.wrapping_add(s).wrapping_add(choice).wrapping_add(*k).wrapping_add(word);
                let s = a.rotate_right($a1) ^ a.rotate_right($a2) ^ a.rotate_right($a3);
                let majority = (a & b) ^ (a & c) ^ (b & c);
                (a, b, c, d, e, f, g, h) =
                    (t.wrapping_add(s).wrapping_add(majority), a, b, c, d.wrapping_add(t), e, f, g);
            }
            for (sum, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
                *sum = sum.wrapping_add(value);
            }
        }
    };
}

sha2!(compress256, u32, SHA256_ROUNDS, 64, 4, [2 13 22], [6 11 25], [7 18 3], [17 19 10]);
sha2!(compress512, u64, SHA512_ROUNDS, 128, 8, [28 34 39], [14 18 41], [1 8 7], [19 61 6]);

const SHA256_START: [u32; 8] =
    [0x6A09_E667, 0xBB67_AE85, 0x3C6E_F372, 0xA54F_F53A, 0x510E_527F, 0x9B05_688C, 0x1F83_D9AB, 0x5BE0_CD19];

#[derive(Clone)]
pub struct Sha256 {
    state: [u32; 8],
    blocks: Blocks<64>,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self { state: SHA256_START, blocks: Blocks::new() }
    }
}

impl Sha256 {
    #[must_use]
    pub fn chain(mut self, data: &[u8]) -> Self {
        self.update(data);
        self
    }

    pub fn update(&mut self, data: &[u8]) {
        self.blocks.update(data, |block| compress256(&mut self.state, block));
    }

    pub fn finish(mut self) -> [u8; 32] {
        self.blocks.finish(8, |block| compress256(&mut self.state, block));
        let mut digest = [0; 32];
        digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state).for_each(|(out, word)| *out = word.to_be_bytes());
        digest
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::default().chain(data).finish()
}

fn wide(mut state: [u64; 8], data: &[u8]) -> [u8; 64] {
    let mut blocks = Blocks::<128>::new();
    blocks.update(data, |block| compress512(&mut state, block));
    blocks.finish(16, |block| compress512(&mut state, block));
    let mut digest = [0; 64];
    digest.as_chunks_mut::<8>().0.iter_mut().zip(state).for_each(|(out, word)| *out = word.to_be_bytes());
    digest
}

pub fn sha512(data: &[u8]) -> [u8; 64] {
    wide(SHA512_START, data)
}

pub fn sha384(data: &[u8]) -> [u8; 48] {
    let mut digest = [0; 48];
    digest.copy_from_slice(&wide(SHA384_START, data)[..48]);
    digest
}
