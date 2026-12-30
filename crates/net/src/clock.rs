pub const PORT: u16 = 123;
pub const MESSAGE: usize = 48;

const VERSION_4_CLIENT: u8 = 4 << 3 | 3;
const MODE: u8 = 7;
const SERVER: u8 = 4;
const WORST_SERVER: u8 = 15;
const ECHO: usize = 24;
const ARRIVED: usize = 32;
const TIME: usize = 40;
const SECONDS_FROM_1900_TO_1970: u32 = 2_208_988_800;

/// The server sends `stamp` back, so that nobody who did not see the question can answer it.
pub fn write_query(stamp: u64) -> [u8; MESSAGE] {
    let mut query = [0; MESSAGE];
    query[0] = VERSION_4_CLIENT;
    query[TIME..].copy_from_slice(&stamp.to_be_bytes());
    query
}

/// The seconds count from 1900 and start again in 2036, which the subtraction gets right until 2106.
fn ns_since_1970([seconds, part]: [u32; 2]) -> u64 {
    const NS_PER_SECOND: u64 = 1_000_000_000;
    let ns = (u64::from(part) * NS_PER_SECOND) >> 32;
    u64::from(seconds.wrapping_sub(SECONDS_FROM_1900_TO_1970)) * NS_PER_SECOND + ns
}

pub fn read_answer(message: &[u8], stamp: u64) -> Option<u64> {
    let message: &[u8; MESSAGE] = message.first_chunk()?;
    let is_answer = message[0] & MODE == SERVER && (1..=WORST_SERVER).contains(&message[1]);
    let time = |at: usize| {
        let (seconds, part) = message[at..].first_chunk::<8>()?.split_first_chunk::<4>()?;
        Some([u32::from_be_bytes(*seconds), u32::from_be_bytes(*part.first_chunk()?)])
    };
    let (arrived, left) = (time(ARRIVED)?, time(TIME)?);
    let is_right = is_answer && message[ECHO..ARRIVED] == stamp.to_be_bytes() && left[0] != 0;
    let left_ns = ns_since_1970(left);
    let spent = if arrived[0] == 0 { 0 } else { left_ns.saturating_sub(ns_since_1970(arrived)) };
    is_right.then(|| left_ns - spent / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: u64 = 0x0102_0304_0506_0708;

    fn answer(seconds: u32) -> [u8; MESSAGE] {
        let mut answer = [0; MESSAGE];
        (answer[0], answer[1]) = (4 << 3 | SERVER, 2);
        answer[ECHO..ECHO + 8].copy_from_slice(&STAMP.to_be_bytes());
        answer[TIME..TIME + 4].copy_from_slice(&seconds.to_be_bytes());
        answer
    }

    #[test]
    fn the_time_counts_from_1970() {
        const NS: u64 = 1_000_000_000;
        assert_eq!(read_answer(&answer(SECONDS_FROM_1900_TO_1970 + 1_798_300_000), STAMP), Some(1_798_300_000 * NS));
        assert_eq!(read_answer(&answer(100), STAMP), Some(2_085_978_596 * NS), "after 2036");
        let mut slow = answer(SECONDS_FROM_1900_TO_1970 + 10);
        slow[TIME + 4] = 0x80;
        slow[ARRIVED..ARRIVED + 4].copy_from_slice(&(SECONDS_FROM_1900_TO_1970 + 10).to_be_bytes());
        assert_eq!(read_answer(&slow, STAMP), Some(10 * NS + NS / 4), "it took half a second");
        assert_eq!(write_query(STAMP)[TIME..], STAMP.to_be_bytes());
    }

    #[test]
    fn other_messages_are_not_answers() {
        let good = answer(SECONDS_FROM_1900_TO_1970 + 1);
        assert_eq!(read_answer(&good, STAMP), Some(1_000_000_000));
        assert_eq!(read_answer(&good, STAMP + 1), None, "to another question");
        assert_eq!(read_answer(&good[..47], STAMP), None, "cut off");
        for (at, value) in [(0, VERSION_4_CLIENT), (1, 0), (1, 16)] {
            let mut bad = good;
            bad[at] = value;
            assert_eq!(read_answer(&bad, STAMP), None);
        }
        assert_eq!(read_answer(&answer(0), STAMP), None, "a server that does not know");
    }
}
