use alloc::vec::Vec;

use crate::bytes::Bytes;
use crate::frames::HEAD;
use crate::reordering::WINDOW;
use crate::{Address, half};

const ACTION: u8 = 0xD0;
pub const REMINDER: u8 = 0x84;
pub const HEAD_OF_REMINDER: usize = 16;
const ABOUT_GROUPS: u8 = 3;
const ASKS: u8 = 0;
const ANSWERS: u8 = 1;
const ENDS: u8 = 2;
const HIGHEST_NUMBER: u16 = 0xFFF;
const IS_CONFIRMED_AT_ONCE: u16 = 1 << 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Asked { token: u8, traffic: u8, first: u16 },
    Accepted { token: u8 },
    Refused { token: u8 },
    MovedOn { traffic: u8, first: u16 },
    Ended { traffic: u8, was_ours: bool },
}

pub fn read(frame: &[u8], own: Address, other: Address) -> Option<Step> {
    if frame.get(4..10)? != own || frame.get(10..16)? != other {
        return None;
    }
    if frame[0] == REMINDER {
        let (traffic, first) = (half(frame.get(16..)?)? >> 12, half(frame.get(18..)?)? >> 4);
        return Some(Step::MovedOn { traffic: traffic as u8, first });
    }
    const SENDER_ENDS_IT: u8 = 1 << 3;
    let body = frame.get(HEAD..).filter(|_| frame[0] == ACTION)?;
    match *body {
        [ABOUT_GROUPS, ASKS, token, low, high, _, _, first_low, first_high, ..] => {
            let how = u16::from_le_bytes([low, high]);
            let traffic = (how >> 2 & 0xF) as u8;
            let first = u16::from_le_bytes([first_low, first_high]) >> 4;
            (how & IS_CONFIRMED_AT_ONCE != 0).then_some(Step::Asked { token, traffic, first })
        }
        [ABOUT_GROUPS, ANSWERS, token, 0, 0, ..] => Some(Step::Accepted { token }),
        [ABOUT_GROUPS, ANSWERS, token, _, _, ..] => Some(Step::Refused { token }),
        [ABOUT_GROUPS, ENDS, _, high, ..] => {
            Some(Step::Ended { traffic: high >> 4, was_ours: high & SENDER_ENDS_IT == 0 })
        }
        _ => None,
    }
}

/// The card gets stuck when its place in the queue moves by a multiple of 64.
pub fn possible_first(number: u16) -> u16 {
    if number.is_multiple_of(WINDOW) { (number + 1) & HIGHEST_NUMBER } else { number }
}

pub fn ask(own: Address, other: Address, token: u8, traffic: u8, first: u16) -> Vec<u8> {
    let how = IS_CONFIRMED_AT_ONCE | u16::from(traffic) << 2 | WINDOW << 6;
    let head = crate::joining::head(ACTION, own, other);
    head.u8(ABOUT_GROUPS).u8(ASKS).u8(token).u16(how).u16(0).u16(first << 4).0
}

/// Without this the other side waits for what will never come.
pub fn move_on(own: Address, other: Address, traffic: u8, first: u16) -> Vec<u8> {
    const IS_SHORT: u16 = 1 << 2;
    let start = Bytes::default().u8(REMINDER).zeros(3).all(&other).all(&own);
    start.u16(IS_SHORT | u16::from(traffic) << 12).u16(first << 4).0
}

pub fn accept(own: Address, other: Address, token: u8, traffic: u8) -> Vec<u8> {
    const YES: u16 = 0;
    let how = IS_CONFIRMED_AT_ONCE | u16::from(traffic) << 2 | WINDOW << 6;
    let head = crate::joining::head(ACTION, own, other);
    head.u8(ABOUT_GROUPS).u8(ANSWERS).u8(token).u16(YES).u16(how).u16(0).0
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: Address = [2, 0, 0, 0, 0, 1];
    const OTHER: Address = [2, 0, 0, 0, 0, 2];

    fn from_other(kind: u8, body: &[u8]) -> Vec<u8> {
        [&[kind, 0, 0, 0][..], &OWN, &OTHER, &OTHER, &[0, 0], body].concat()
    }

    #[test]
    fn a_question_about_groups_is_read_and_answered() {
        let asks = from_other(ACTION, &[3, 0, 9, 0x16, 0x10, 0, 0, 0x50, 0x12]);
        assert_eq!(read(&asks, OWN, OTHER), Some(Step::Asked { token: 9, traffic: 5, first: 0x125 }));
        assert_eq!(read(&asks, OTHER, OWN), None);
        assert_eq!(read(&asks[..asks.len() - 1], OWN, OTHER), None);
        let is_delayed = from_other(ACTION, &[3, 0, 9, 0x14, 0x10, 0, 0, 0x50, 0x12]);
        assert_eq!(read(&is_delayed, OWN, OTHER), None);
        let ends = from_other(ACTION, &[3, 2, 0, 0x58, 1, 0]);
        assert_eq!(read(&ends, OWN, OTHER), Some(Step::Ended { traffic: 5, was_ours: false }));
        let ends = from_other(ACTION, &[3, 2, 0, 0x50, 1, 0]);
        assert_eq!(read(&ends, OWN, OTHER), Some(Step::Ended { traffic: 5, was_ours: true }));
        let reminds = [&[REMINDER, 0, 0, 0][..], &OWN, &OTHER, &[4, 0x50, 0x50, 0x12]].concat();
        assert_eq!(read(&reminds, OWN, OTHER), Some(Step::MovedOn { traffic: 5, first: 0x125 }));
        assert_eq!(accept(OWN, OTHER, 9, 5)[HEAD..], [3, 1, 9, 0, 0, 0x16, 0x10, 0, 0]);
    }

    #[test]
    fn the_other_side_reads_an_own_question_and_answers_it() {
        assert_eq!(
            read(&ask(OTHER, OWN, 3, 0, 0x125), OWN, OTHER),
            Some(Step::Asked { token: 3, traffic: 0, first: 0x125 })
        );
        let answer = |state: u8| read(&from_other(ACTION, &[3, 1, 3, state, 0, 2, 0x10, 0, 0]), OWN, OTHER);
        assert_eq!((answer(0), answer(37)), (Some(Step::Accepted { token: 3 }), Some(Step::Refused { token: 3 })));
        assert_eq!(read(&move_on(OTHER, OWN, 5, 0x125), OWN, OTHER), Some(Step::MovedOn { traffic: 5, first: 0x125 }));
        assert_eq!([0, 1, 63, 64, 0xFC0].map(possible_first), [1, 1, 63, 65, 0xFC1]);
    }
}
