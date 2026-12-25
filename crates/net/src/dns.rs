use crate::{Address, address_at, put, u16_at};

pub const LARGEST_QUERY: usize = 256;
const HEADER: usize = 12;
const LONGEST_LABEL: usize = 63;
const WANTS_RECURSION: u16 = 0x0100;
const ADDRESS: u16 = 1;
const INTERNET: u16 = 1;
const IS_POINTER: u8 = 0xC0;

pub fn write_query(out: &mut [u8; LARGEST_QUERY], id: u16, host: &[u8]) -> Option<usize> {
    let host = host.strip_suffix(b".").unwrap_or(host);
    out.fill(0);
    put(out, 0, &id.to_be_bytes());
    put(out, 2, &WANTS_RECURSION.to_be_bytes());
    put(out, 4, &1u16.to_be_bytes());
    let mut at = HEADER;
    for label in host.split(|&byte| byte == b'.') {
        let end = at + 1 + label.len();
        if !(1..=LONGEST_LABEL).contains(&label.len()) || end + 5 > out.len() {
            return None;
        }
        out[at] = label.len() as u8;
        put(out, at + 1, label);
        at = end;
    }
    put(out, at + 1, &ADDRESS.to_be_bytes());
    put(out, at + 3, &INTERNET.to_be_bytes());
    Some(at + 5)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Address(Address),
    NoAddress,
    OfAnotherQuery,
}

fn after_name(message: &[u8], mut at: usize) -> Option<usize> {
    loop {
        match *message.get(at)? {
            0 => return Some(at + 1),
            len if len & IS_POINTER == IS_POINTER => return Some(at + 2),
            len => at += 1 + usize::from(len),
        }
    }
}

fn find_address(message: &[u8]) -> Option<Address> {
    let mut at = after_name(message, HEADER)? + 4;
    for _ in 0..u16_at(message, 6) {
        at = after_name(message, at)?;
        let record = message.get(at..at + 10)?;
        let (kind, len) = (u16_at(record, 0), usize::from(u16_at(record, 8)));
        let data = message.get(at + 10..at + 10 + len)?;
        if kind == ADDRESS && len == 4 {
            return Some(address_at(data, 0));
        }
        at += 10 + len;
    }
    None
}

pub fn read_answer(message: &[u8], id: u16) -> Answer {
    const IS_ANSWER: u8 = 0x80;
    if message.len() < HEADER || u16_at(message, 0) != id || message[2] & IS_ANSWER == 0 {
        return Answer::OfAnotherQuery;
    }
    find_address(message).map_or(Answer::NoAddress, Answer::Address)
}
