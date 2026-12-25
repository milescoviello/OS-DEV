use crate::Entry;

const BLOCK: usize = 512;
const MAX_NAME: usize = 100;

fn octal(field: &[u8]) -> usize {
    let digits = field.iter().skip_while(|&&byte| byte == b' ').take_while(|byte| matches!(byte, b'0'..=b'7'));
    digits.fold(0, |value, digit| value * 8 + usize::from(digit - b'0'))
}

const DIRECTORY: u8 = b'5';

struct Header<'a> {
    name: &'a [u8],
    size: usize,
    kind: u8,
    after: &'a [u8],
}

fn headers(mut rest: &[u8]) -> impl Iterator<Item = Header<'_>> {
    let mut empty_blocks = 0;
    core::iter::from_fn(move || {
        loop {
            let (header, after) = rest.split_first_chunk::<BLOCK>()?;
            rest = after;
            if header[0] != 0 {
                empty_blocks = 0;
                let name = header[..MAX_NAME].split(|&byte| byte == 0).next()?;
                let size = octal(&header[124..136]);
                rest = rest.get(size.next_multiple_of(BLOCK)..).unwrap_or_default();
                return Some(Header { name, size, kind: header[156], after });
            }
            empty_blocks += 1;
            if empty_blocks == 2 {
                return None;
            }
        }
    })
}

pub fn list(archive: &[u8]) -> impl Iterator<Item = Entry<'_>> {
    headers(archive).map(|Header { name, size, kind, .. }| {
        let is_directory = kind == DIRECTORY;
        Entry { name, size: if is_directory { 0 } else { size }, is_directory }
    })
}

/// A cut archive gives the files before the cut.
pub fn extract(archive: &[u8], mut file: impl FnMut(&[u8], &[u8])) -> Option<usize> {
    if archive.len() < BLOCK {
        return None;
    }
    let mut count = 0;
    for Header { name, size, kind, after } in headers(archive) {
        let Some(data) = after.get(..size) else { break };
        if matches!(kind, 0 | b'0') {
            file(name, data);
            count += 1;
        }
    }
    Some(count)
}
