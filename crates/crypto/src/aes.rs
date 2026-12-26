use crate::Invalid;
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

const INVERSE_SBOX: [u8; 256] = {
    let mut inverse = [0; 256];
    let mut index = 0;
    while index < 256 {
        inverse[AES_SBOX[index] as usize] = index as u8;
        index += 1;
    }
    inverse
};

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

    pub fn decrypt(&self, state: &mut [u8; BLOCK]) {
        for (round, key) in self.0.iter().enumerate().skip(1).rev() {
            xor(state, key);
            if round != ROUNDS {
                for column in state.as_chunks_mut::<4>().0 {
                    let [a, b, c, d] = *column;
                    let all = a ^ b ^ c ^ d;
                    let (even, odd) = (double(double(a ^ c)), double(double(b ^ d)));
                    let rest = all ^ double(even ^ odd);
                    *column = [
                        a ^ rest ^ even ^ double(a ^ b),
                        b ^ rest ^ odd ^ double(b ^ c),
                        c ^ rest ^ even ^ double(c ^ d),
                        d ^ rest ^ odd ^ double(d ^ a),
                    ];
                }
            }
            let old = *state;
            for (i, byte) in old.into_iter().enumerate() {
                state[(i + 4 * (i % 4)) % BLOCK] = INVERSE_SBOX[usize::from(byte)];
            }
        }
        xor(state, &self.0[0]);
    }

    /// RFC 3394. The first half of the result only comes out right with the right key.
    pub fn unwrap<'a>(&self, wrapped: &'a mut [u8]) -> Result<&'a [u8], Invalid> {
        const HALF: usize = BLOCK / 2;
        const EXPECTED: [u8; HALF] = [0xA6; HALF];
        const ROUNDS: usize = 6;
        let (halves, []) = wrapped.as_chunks_mut::<HALF>() else { return Err(Invalid) };
        let [first, rest @ ..] = halves else { return Err(Invalid) };
        if rest.len() < 2 {
            return Err(Invalid);
        }
        let count = rest.len();
        for round in (0..ROUNDS).rev() {
            for (index, half) in rest.iter_mut().enumerate().rev() {
                let step = (count * round + index + 1) as u64;
                let mut block = [0; BLOCK];
                block[..HALF].copy_from_slice(&(u64::from_be_bytes(*first) ^ step).to_be_bytes());
                block[HALF..].copy_from_slice(half);
                self.decrypt(&mut block);
                first.copy_from_slice(&block[..HALF]);
                half.copy_from_slice(&block[HALF..]);
            }
        }
        let is_right = core::hint::black_box(u64::from_be_bytes(*first) ^ u64::from_be_bytes(EXPECTED)) == 0;
        if is_right { Ok(rest.as_flattened()) } else { Err(Invalid) }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_comes_back() {
        let aes = Aes128::new(&core::array::from_fn(|index| index as u8));
        let mut block = core::array::from_fn(|index| (index * 0x11) as u8);
        aes.encrypt(&mut block);
        assert_eq!(block[..4], [0x69, 0xC4, 0xE0, 0xD8], "FIPS 197");
        aes.decrypt(&mut block);
        assert_eq!(block, core::array::from_fn(|index| (index * 0x11) as u8));
    }

    #[test]
    fn a_wrapped_key_is_unwrapped_as_in_rfc_3394() {
        let aes = Aes128::new(&core::array::from_fn(|index| index as u8));
        let wrapped: [u8; 24] = 0x1FA6_8B0A_8112_B447_u64
            .to_be_bytes()
            .into_iter()
            .chain(0xAEF3_4BD8_FB5A_7B82_9D3E_8623_71D2_CFE5_u128.to_be_bytes())
            .collect::<std::vec::Vec<_>>()
            .try_into()
            .unwrap();
        let key: [u8; 16] = core::array::from_fn(|index| (index * 0x11) as u8);
        assert_eq!(aes.unwrap(&mut wrapped.clone()), Ok(&key[..]));
        for place in 0..24 {
            let mut wrong = wrapped;
            wrong[place] ^= 1;
            assert_eq!(aes.unwrap(&mut wrong), Err(Invalid));
        }
        for len in [0, 8, 16, 23] {
            let mut short = wrapped;
            assert_eq!(aes.unwrap(&mut short[..len]), Err(Invalid));
        }
    }
}
