use crate::word;

const LENGTH: u32 = 0x3FFF;
const HEAD: usize = 8;
const ALIGNMENT: usize = 64;
/// The card writes this behind the last message of a buffer.
const NO_MESSAGE: u32 = 0x5555_0000;
const BY_ITSELF: u8 = 1 << 7;
const FAILED: u8 = 1 << 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message<'a> {
    pub code: u8,
    pub group: u8,
    pub index: u8,
    queue: u8,
    pub data: &'a [u8],
}

impl Message<'_> {
    pub fn answers(&self, index: u8) -> bool {
        self.queue == 0 && self.index == index
    }

    pub fn is_by_itself(&self) -> bool {
        self.queue & BY_ITSELF != 0
    }

    pub fn has_failed(&self) -> bool {
        self.group & FAILED != 0
    }
}

pub fn messages(buffer: &[u8]) -> impl Iterator<Item = Message<'_>> {
    let mut rest = buffer;
    core::iter::from_fn(move || {
        let first = word(rest).filter(|&first| first != NO_MESSAGE)?;
        let len = 4 + (first & LENGTH) as usize;
        let &[code, group, index, queue] = rest.get(4..HEAD)? else { return None };
        let data = rest.get(HEAD..len)?;
        rest = rest.get(len.next_multiple_of(ALIGNMENT)..).unwrap_or_default();
        Some(Message { code, group, index, queue, data })
    })
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    fn message(head: [u8; 4], data: &[u8]) -> Vec<u8> {
        let mut message = (0x4000_0000 | 4 + data.len() as u32).to_le_bytes().to_vec();
        message.extend(head);
        message.extend(data);
        message.resize(message.len().next_multiple_of(ALIGNMENT), 0xAA);
        message
    }

    #[test]
    fn a_buffer_holds_messages_until_the_mark() {
        let mut buffer = [message([1, 0, 3, 0], b"answer"), message([0xC1, 0x40, 0, 0x80], &[7; 100])].concat();
        buffer.extend(NO_MESSAGE.to_le_bytes());
        buffer.extend([1; 60]);
        let found: Vec<_> = messages(&buffer).collect();
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].code, found[0].data), (1, &b"answer"[..]));
        assert!(found[0].answers(3) && !found[0].answers(4) && !found[0].is_by_itself() && !found[0].has_failed());
        assert_eq!((found[1].code, found[1].data.len()), (0xC1, 100));
        assert!(!found[1].answers(0) && found[1].is_by_itself() && found[1].has_failed());
    }

    #[test]
    fn a_message_that_is_cut_ends_the_buffer() {
        let buffer = message([1, 0, 0, 0], &[5; 20]);
        assert_eq!(messages(&buffer[..27]).count(), 0);
        assert_eq!(messages(&buffer[..28]).count(), 1);
        assert_eq!(messages(&[0; 64]).count(), 0);
        assert_eq!(messages(&[]).count(), 0);
    }
}
