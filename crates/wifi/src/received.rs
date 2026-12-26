use crate::networks::signal;
use crate::{half, word};

pub const HEARD: u8 = 0xC0;
pub const FRAME: u8 = 0xC1;

/// The card says how it heard a frame in a message of its own, before the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub at_us: u32,
    pub channel: u8,
    pub signal: i8,
}

impl Heard {
    pub fn read(data: &[u8]) -> Option<Self> {
        const AT: usize = 4;
        const CHANNEL: usize = 22;
        const STRENGTHS: usize = 24 + 4;
        let channel = half(data.get(CHANNEL..)?)? as u8;
        let at_us = word(data.get(AT..)?)?;
        Some(Self { at_us, channel, signal: signal(word(data.get(STRENGTHS..)?)?) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Received<'a> {
    pub frame: &'a [u8],
    pub state: u32,
}

impl<'a> Received<'a> {
    /// The card has opened it, and the code at its end was right.
    pub fn is_opened(&self) -> bool {
        const KIND: u32 = 7 << 8;
        const AES: u32 = 2 << 8;
        const HAS_RIGHT_CODE: u32 = 1 << 6;
        const IS_DONE: u32 = 1 << 11;
        self.state & (KIND | HAS_RIGHT_CODE | IS_DONE) == AES | HAS_RIGHT_CODE | IS_DONE
    }

    pub fn read(data: &'a [u8]) -> Option<Self> {
        const HEAD: usize = 4;
        const IS_WHOLE: u32 = 0b11;
        let end = HEAD + usize::from(half(data)?);
        let state = word(data.get(end..)?).filter(|state| state & IS_WHOLE == IS_WHOLE)?;
        Some(Self { frame: &data[HEAD..end], state })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_comes_with_its_length_and_state() {
        let data = [3, 0, 9, 9, 1, 2, 3, 0b111, 0, 0, 0, 5];
        assert_eq!(Received::read(&data), Some(Received { frame: &[1, 2, 3], state: 7 }));
        assert_eq!(Received::read(&data[..10]), None);
        assert_eq!(Received::read(&[3, 0, 9, 9, 1, 2, 3, 0b01, 0, 0, 0]), None, "a wrong checksum");
        assert_eq!(Received::read(&[]), None);
    }

    #[test]
    fn the_message_before_says_how_it_was_heard() {
        let mut data = [0; 64];
        (data[22], data[28], data[29]) = (36, 60, 48);
        assert_eq!(Heard::read(&data), Some(Heard { at_us: 0, channel: 36, signal: -48 }));
        assert_eq!(Heard::read(&data[..30]), None);
    }
}
