use alloc::vec::Vec;

use super::at;

/// A byte in quotes that would mean something to the shell gets this bit until a command uses it.
const MARK: u8 = 0x80;

pub fn is_marked(byte: u8) -> bool {
    byte & MARK != 0
}

pub fn unmark(text: &mut [u8]) {
    text.iter_mut().for_each(|byte| *byte &= !MARK);
}

pub fn unmarked(text: &[u8]) -> Vec<u8> {
    text.iter().map(|byte| byte & !MARK).collect()
}

/// What stands in `$( )` keeps its quotes, because it goes through here again when it runs.
pub fn mark_quoted(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut quote = None;
    let mut index = 0;
    while let Some(&byte) = line.get(index) {
        let next = at(line, index + 1);
        if quote != Some(b'\'') && byte == b'$' && next == b'(' {
            let len = substitution_len(&line[index + 2..]);
            out.extend_from_slice(&line[index..index + 2 + len]);
            index += 2 + len;
            continue;
        }
        index += 1;
        match quote {
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None => out.push(byte),
            Some(open) if open == byte => quote = None,
            Some(b'"') if byte == b'\\' && matches!(next, b'"' | b'\\' | b'$' | b'`') => {
                out.push(next | MARK);
                index += 1;
            }
            Some(open) => {
                let is_special = b" \t;|&<>*?~\"'".contains(&byte) || open == b'\'' && b"(){},$`".contains(&byte);
                out.push(if is_special { byte | MARK } else { byte });
            }
        }
    }
    out
}

pub fn substitution_len(text: &[u8]) -> usize {
    substitution(text).1
}

pub fn substitution(text: &[u8]) -> (&[u8], usize) {
    let mut depth = 1;
    for (index, byte) in text.iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return (&text[..index], index + 1);
        }
    }
    (text, text.len())
}
