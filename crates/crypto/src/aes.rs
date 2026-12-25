use crate::tables::AES_SBOX;

const ROUNDS: usize = 10;
pub const BLOCK: usize = 16;

// The S-box is a table, so the time of a lookup can depend on the key.
pub struct Aes128([[u8; BLOCK]; ROUNDS + 1]);

fn double(x: u8) -> u8 {
    (x << 1) ^ ((x >> 7) * 0x1B)
}

fn xor(state: &mut [u8; BLOCK], key: &[u8; BLOCK]) {
    *state = (u128::from_ne_bytes(*state) ^ u128::from_ne_bytes(*key)).to_ne_bytes();
}

impl Aes128 {
    pub fn new(key: &[u8; BLOCK]) -> Self {
        let mut round_keys = [*key; ROUNDS + 1];
        let mut constant = 1;
        for round in 1..=ROUNDS {
            let previous = round_keys[round - 1];
            let [_, _, _, last] = *previous.as_chunks::<4>().0 else { unreachable!() };
            let mut word = [last[1], last[2], last[3], last[0]].map(|byte| AES_SBOX[usize::from(byte)]);
            word[0] ^= constant;
            constant = double(constant);
            for (out, before) in round_keys[round].as_chunks_mut::<4>().0.iter_mut().zip(previous.as_chunks::<4>().0) {
                word.iter_mut().zip(before).for_each(|(byte, old)| *byte ^= old);
                *out = word;
            }
        }
        Self(round_keys)
    }

    pub fn encrypt(&self, state: &mut [u8; BLOCK]) {
        xor(state, &self.0[0]);
        for (round, key) in self.0.iter().enumerate().skip(1) {
            let old = *state;
            for (i, byte) in state.iter_mut().enumerate() {
                *byte = AES_SBOX[usize::from(old[(i + 4 * (i % 4)) % BLOCK])];
            }
            if round != ROUNDS {
                for column in state.as_chunks_mut::<4>().0 {
                    let [a, b, c, d] = *column;
                    let all = a ^ b ^ c ^ d;
                    *column = [
                        a ^ all ^ double(a ^ b),
                        b ^ all ^ double(b ^ c),
                        c ^ all ^ double(c ^ d),
                        d ^ all ^ double(d ^ a),
                    ];
                }
            }
            xor(state, key);
        }
    }

    pub fn apply_counter(&self, data: &mut [u8], start: &[u8; BLOCK], first_block: u64) {
        let mut counter = u128::from_be_bytes(*start).wrapping_add(first_block.into());
        for chunk in data.chunks_mut(BLOCK) {
            let mut stream = counter.to_be_bytes();
            self.encrypt(&mut stream);
            chunk.iter_mut().zip(stream).for_each(|(byte, key)| *byte ^= key);
            counter = counter.wrapping_add(1);
        }
    }
}
