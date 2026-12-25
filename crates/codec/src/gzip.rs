use crate::crc32;
use crate::deflate::{Matcher, deflate};
use crate::inflate::inflate;

const HEADER: [u8; 10] = [0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 0xFF];
const SMALLEST: usize = 18;

const HAS_CHECKSUM: u8 = 0x02;
const HAS_EXTRA: u8 = 0x04;
const HAS_NAME: u8 = 0x08;
const HAS_COMMENT: u8 = 0x10;

pub fn compress(matcher: &mut Matcher, input: &[u8], out: &mut [u8]) -> Option<usize> {
    let (header, rest) = out.split_first_chunk_mut()?;
    *header = HEADER;
    let len = deflate(matcher, input, rest)?;
    let trailer = rest.get_mut(len..len + 8)?;
    trailer[..4].copy_from_slice(&crc32(input).to_le_bytes());
    trailer[4..].copy_from_slice(&(input.len() as u32).to_le_bytes());
    Some(HEADER.len() + len + 8)
}

fn after_text(input: &[u8]) -> Option<&[u8]> {
    input.get(input.iter().position(|&byte| byte == 0)? + 1..)
}

pub fn decompress(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let ([0x1F, 0x8B, 8, flags, ..], mut rest) = input.split_first_chunk::<10>()? else { return None };
    if input.len() < SMALLEST {
        return None;
    }
    if flags & HAS_EXTRA != 0 {
        let (len, extra) = rest.split_first_chunk()?;
        rest = extra.get(usize::from(u16::from_le_bytes(*len))..)?;
    }
    for flag in [HAS_NAME, HAS_COMMENT] {
        if flags & flag != 0 {
            rest = after_text(rest)?;
        }
    }
    if flags & HAS_CHECKSUM != 0 {
        rest = rest.get(2..)?;
    }
    inflate(rest, out)
}
