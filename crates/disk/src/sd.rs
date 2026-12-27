//! What a memory card says about itself. An answer comes in four words, without the last 8 of its 136 bits.

pub type LongAnswer = [u32; 4];

const SECTORS_PER_UNIT: u64 = 1024;
pub const EXTENDED_LEN: usize = 512;

fn bits(answer: &LongAnswer, last: usize, first: usize) -> u64 {
    let whole = answer.iter().rev().fold(0u128, |whole, &word| whole << 32 | u128::from(word));
    (whole >> (first - 8) & ((1 << (last - first + 1)) - 1)) as u64
}

/// The sectors of a card, from the register that says how it is made.
pub fn sectors(description: &LongAnswer, is_multimedia_card: bool) -> Option<u64> {
    if !is_multimedia_card && bits(description, 127, 126) == 1 {
        return Some((bits(description, 69, 48) + 1) * SECTORS_PER_UNIT);
    }
    let block_bits = bits(description, 83, 80);
    let blocks = (bits(description, 73, 62) + 1) << (bits(description, 49, 47) + 2);
    (9..=11).contains(&block_bits).then(|| blocks << (block_bits - 9))
}

/// A multimedia card with more than 2 GB has the count in a register of its own.
pub fn sectors_of_large(extended: &[u8; EXTENDED_LEN]) -> Option<u64> {
    let [a, b, c, d] = [extended[212], extended[213], extended[214], extended[215]];
    Some(u32::from_le_bytes([a, b, c, d]).into()).filter(|&sectors| sectors != 0)
}

pub fn name(identity: &LongAnswer) -> [u8; 5] {
    core::array::from_fn(|index| bits(identity, 103 - index * 8, 96 - index * 8) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(set: &[(usize, u128)]) -> LongAnswer {
        let whole = set.iter().fold(0u128, |whole, &(first, value)| whole | value << (first - 8));
        core::array::from_fn(|word| (whole >> (word * 32)) as u32)
    }

    #[test]
    fn small_and_large_cards_say_their_size_in_two_ways() {
        let small = answer(&[(80, 9), (62, 4095), (47, 7)]);
        assert_eq!(sectors(&small, false), Some(4096 << 9));
        let two_gigabytes = answer(&[(80, 10), (62, 4095), (47, 7)]);
        assert_eq!(sectors(&two_gigabytes, false), Some(4096 << 10));
        let large = answer(&[(126, 1), (80, 9), (48, 60_000)]);
        assert_eq!(sectors(&large, false), Some(60_001 * 1024));
        assert_eq!(sectors(&answer(&[(80, 3)]), false), None);
    }

    #[test]
    fn the_name_is_in_the_middle_of_the_identity() {
        let identity = answer(&[(120, 3), (96, 0x53), (88, 0x4C), (80, 0x33), (72, 0x32), (64, 0x47)]);
        assert_eq!(&name(&identity), b"SL32G");
    }
}
