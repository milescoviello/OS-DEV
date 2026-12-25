use crate::text::{count, until};

const FINAL: u8 = 0x80;
const MASKED: u8 = 0x80;
const TWO_BYTES: u8 = 126;
const EIGHT_BYTES: u8 = 127;
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub struct Header {
    pub last: bool,
    pub opcode: u8,
    pub len: u64,
}

pub enum Frame {
    Partial,
    TooLong(Header),
    Whole(Header, usize),
}

fn apply_mask(bytes: &mut [u8], mask: [u8; 4]) {
    for (byte, mask) in bytes.iter_mut().zip(mask.iter().cycle()) {
        *byte ^= mask;
    }
}

struct Output<'a> {
    bytes: &'a mut [u8],
    len: usize,
}

impl Output<'_> {
    fn add(&mut self, bytes: &[u8]) -> Option<()> {
        self.bytes.get_mut(self.len..self.len + bytes.len())?.copy_from_slice(bytes);
        self.len += bytes.len();
        Some(())
    }
}

pub fn write_frame(opcode: u8, payload: &[u8], mask: Option<[u8; 4]>, out: &mut [u8]) -> Option<usize> {
    let mut out = Output { bytes: out, len: 0 };
    let masked = if mask.is_some() { MASKED } else { 0 };
    out.add(&[FINAL | opcode & 15])?;
    match payload.len() {
        len @ 0..126 => out.add(&[masked | len as u8])?,
        len @ 126..=0xFFFF => {
            out.add(&[masked | TWO_BYTES])?;
            out.add(&(len as u16).to_be_bytes())?;
        }
        len => {
            out.add(&[masked | EIGHT_BYTES])?;
            out.add(&(len as u64).to_be_bytes())?;
        }
    }
    out.add(mask.as_ref().map_or(&[][..], |mask| mask))?;
    let start = out.len;
    out.add(payload)?;
    apply_mask(&mut out.bytes[start..out.len], mask.unwrap_or_default());
    Some(out.len)
}

pub fn read_frame(input: &[u8], payload: &mut [u8]) -> Frame {
    fn header(input: &[u8]) -> Option<(Header, [u8; 4], usize)> {
        let (&[first, second], mut rest) = input.split_first_chunk()?;
        let len = match second & !MASKED {
            TWO_BYTES => {
                let (len, after) = rest.split_first_chunk()?;
                rest = after;
                u64::from(u16::from_be_bytes(*len))
            }
            EIGHT_BYTES => {
                let (len, after) = rest.split_first_chunk()?;
                rest = after;
                u64::from_be_bytes(*len)
            }
            len => u64::from(len),
        };
        let mut mask = [0; 4];
        if second & MASKED != 0 {
            let (bytes, after) = rest.split_first_chunk()?;
            (mask, rest) = (*bytes, after);
        }
        let header = Header { last: first & FINAL != 0, opcode: first & 15, len };
        Some((header, mask, input.len() - rest.len()))
    }
    let Some((header, mask, start)) = header(input) else { return Frame::Partial };
    let Some(payload) = usize::try_from(header.len).ok().and_then(|len| payload.get_mut(..len)) else {
        return Frame::TooLong(header);
    };
    let Some(from) = input[start..].get(..payload.len()) else { return Frame::Partial };
    payload.copy_from_slice(from);
    apply_mask(payload, mask);
    let end = start + payload.len();
    Frame::Whole(header, end)
}

pub fn base64(bytes: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut out = Output { bytes: out, len: 0 };
    for group in bytes.chunks(3) {
        let mut padded = [0; 4];
        padded[1..=group.len()].copy_from_slice(group);
        let bits = u32::from_be_bytes(padded);
        let mut text = [18, 12, 6, 0].map(|shift| BASE64[(bits >> shift & 63) as usize]);
        text[group.len() + 1..].fill(b'=');
        out.add(&text)?;
    }
    Some(out.len)
}

pub fn write_handshake(authority: &[u8], path: &[u8], key: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut out = Output { bytes: out, len: 0 };
    let parts: [&[u8]; 7] = [
        b"GET ",
        path,
        b" HTTP/1.1\r\nHost: ",
        authority,
        b"\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ",
        key,
        b"\r\nSec-WebSocket-Version: 13\r\n\r\n",
    ];
    parts.iter().try_for_each(|part| out.add(part))?;
    Some(out.len)
}

pub fn handshake_status(response: &[u8]) -> Option<u16> {
    let rest = response.strip_prefix(b"HTTP/1.").filter(|_| response.len() >= 12)?;
    let rest = &rest[until(rest, |byte| byte == b' ').len()..];
    let digits: &[u8; 3] = rest[count(rest, |byte| byte == b' ')..].first_chunk()?;
    digits.iter().try_fold(0, |status, &digit| Some(status * 10 + char::from(digit).to_digit(10)? as u16))
}
