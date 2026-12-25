use alloc::vec::Vec;

use super::at;

const SPECIAL: &[u8] = b" \t;|&<>*?~\"'(){},$`\\";

/// A byte in quotes that would mean something to the shell becomes a control byte until a command uses it. The control
/// bytes that text has are not among them.
const MARKS: &[u8; SPECIAL.len()] = b"\x01\x02\x03\x04\x05\x06\x07\x08\x0E\x0F\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19";

fn translated(byte: u8, from: &[u8], to: &[u8]) -> u8 {
    from.iter().position(|&other| other == byte).map_or(byte, |index| to[index])
}

fn mark(byte: u8) -> u8 {
    translated(byte, SPECIAL, MARKS)
}

pub fn is_marked(byte: u8) -> bool {
    MARKS.contains(&byte)
}

pub fn unmark(text: &mut [u8]) {
    text.iter_mut().for_each(|byte| *byte = translated(*byte, MARKS, SPECIAL));
}

pub fn unmarked(text: &[u8]) -> Vec<u8> {
    let mut text = text.to_vec();
    unmark(&mut text);
    text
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
                out.push(mark(next));
                index += 1;
            }
            Some(open) => {
                let is_special = b" \t;|&<>*?~\"'".contains(&byte) || open == b'\'' && b"(){},$`".contains(&byte);
                out.push(if is_special { mark(byte) } else { byte });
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
