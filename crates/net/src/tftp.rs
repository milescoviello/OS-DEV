use crate::{put, u16_at};

pub const PORT: u16 = 69;
pub const LARGEST_REQUEST: usize = 256;
pub const FULL_BLOCK: usize = 512;
const LONGEST_NAME: usize = 220;
const READ: [u8; 2] = [0, 1];
const DATA: u16 = 3;
const ACKNOWLEDGE: [u8; 2] = [0, 4];
const ERROR: u16 = 5;
const AS_BYTES: &[u8] = b"octet\0";

pub fn write_request(out: &mut [u8; LARGEST_REQUEST], name: &[u8]) -> Option<usize> {
    if name.is_empty() || name.len() > LONGEST_NAME || name.contains(&0) {
        return None;
    }
    let end = 2 + name.len();
    put(out, 0, &READ);
    put(out, 2, name);
    out[end] = 0;
    put(out, end + 1, AS_BYTES);
    Some(end + 1 + AS_BYTES.len())
}

pub fn acknowledge(block: u16) -> [u8; 4] {
    let ([a, b], [c, d]) = (ACKNOWLEDGE, block.to_be_bytes());
    [a, b, c, d]
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message<'a> {
    Data { block: u16, data: &'a [u8] },
    Error,
}

pub fn read(message: &[u8]) -> Option<Message<'_>> {
    let (header, data) = message.split_at_checked(4)?;
    match u16_at(header, 0) {
        DATA => Some(Message::Data { block: u16_at(header, 2), data }),
        ERROR => Some(Message::Error),
        _ => None,
    }
}
