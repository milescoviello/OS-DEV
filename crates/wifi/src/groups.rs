use alloc::vec::Vec;

use crate::frames::HEAD;
use crate::reordering::WINDOW;
use crate::{Address, half};

const ACTION: u8 = 0xD0;
const REMINDER: u8 = 0x84;
const ABOUT_GROUPS: u8 = 3;
const ASKS: u8 = 0;
const ANSWERS: u8 = 1;
const ENDS: u8 = 2;
const IS_CONFIRMED_AT_ONCE: u16 = 1 << 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Asked { token: u8, traffic: u8, first: u16 },
    MovedOn { traffic: u8, first: u16 },
    Ended { traffic: u8 },
}

/// The other side sends frames in groups after it has asked for that.
pub fn read(frame: &[u8], own: Address, other: Address) -> Option<Step> {
    if frame.get(4..10)? != own || frame.get(10..16)? != other {
        return None;
    }
    if frame[0] == REMINDER {
        let (traffic, first) = (half(frame.get(16..)?)? >> 12, half(frame.get(18..)?)? >> 4);
        return Some(Step::MovedOn { traffic: traffic as u8, first });
    }
    let body = frame.get(HEAD..).filter(|_| frame[0] == ACTION)?;
    match *body {
        [ABOUT_GROUPS, ASKS, token, low, high, _, _, first_low, first_high, ..] => {
            let how = u16::from_le_bytes([low, high]);
            let traffic = (how >> 2 & 0xF) as u8;
            let first = u16::from_le_bytes([first_low, first_high]) >> 4;
            (how & IS_CONFIRMED_AT_ONCE != 0).then_some(Step::Asked { token, traffic, first })
        }
        [ABOUT_GROUPS, ENDS, _, high, ..] => Some(Step::Ended { traffic: high >> 4 }),
        _ => None,
    }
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
        assert_eq!(read(&ends, OWN, OTHER), Some(Step::Ended { traffic: 5 }));
        let reminds = [&[REMINDER, 0, 0, 0][..], &OWN, &OTHER, &[4, 0x50, 0x50, 0x12]].concat();
        assert_eq!(read(&reminds, OWN, OTHER), Some(Step::MovedOn { traffic: 5, first: 0x125 }));
        assert_eq!(accept(OWN, OTHER, 9, 5)[HEAD..], [3, 1, 9, 0, 0, 0x16, 0x10, 0, 0]);
    }
}
