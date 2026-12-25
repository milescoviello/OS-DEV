use super::quote::substitution_len;
use super::{at, from};

fn starts_with_word(text: &[u8], word: &[u8]) -> bool {
    text.starts_with(word) && matches!(at(text, word.len()), 0 | b' ' | b';')
}

fn is_any_word(text: &[u8], words: &[&[u8]]) -> bool {
    words.iter().any(|word| starts_with_word(text, word))
}

fn word_len(text: &[u8]) -> usize {
    let mut index = 0;
    while !matches!(at(text, index), 0 | b' ' | b';') {
        let byte = text[index];
        index += 1;
        if byte == b'"' || byte == b'\'' {
            index += from(text, index).iter().position(|&end| end == byte).map_or(text.len() - index, |len| len + 1);
        } else if byte == b'$' && at(text, index) == b'(' {
            index += 1 + substitution_len(&text[index + 1..]);
        }
    }
    index
}

pub fn command_len(line: &[u8]) -> usize {
    const OPENS: [&[u8]; 5] = [b"if", b"for", b"while", b"until", b"case"];
    const CLOSES: [&[u8]; 3] = [b"fi", b"done", b"esac"];
    const BEFORE_A_COMMAND: [&[u8]; 3] = [b"then", b"do", b"else"];
    let (mut index, mut depth, mut is_command) = (0, 0_u32, true);
    while index < line.len() {
        let rest = &line[index..];
        if rest.starts_with(b"$(") {
            index += 2 + substitution_len(&rest[2..]);
            is_command = false;
            continue;
        }
        match rest[0] {
            b';' if depth == 0 => break,
            b';' => is_command = true,
            b' ' => {}
            _ => {
                if is_command && is_any_word(rest, &OPENS) {
                    depth += 1;
                } else if is_command && is_any_word(rest, &CLOSES) {
                    depth = depth.saturating_sub(1);
                }
                is_command = is_command && is_any_word(rest, &BEFORE_A_COMMAND);
                index += word_len(rest);
                continue;
            }
        }
        index += 1;
    }
    index
}

pub fn find_and_or(line: &[u8]) -> Option<usize> {
    let (mut index, mut quote, mut depth) = (0, 0, 0_u32);
    while index < line.len() {
        let (byte, rest) = (line[index], &line[index..]);
        match byte {
            _ if quote != 0 => quote = if byte == quote { 0 } else { quote },
            b'"' | b'\'' => quote = byte,
            b'$' if at(rest, 1) == b'(' => {
                depth += 1;
                index += 1;
            }
            b'(' if depth > 0 => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && (rest.starts_with(b"&&") || rest.starts_with(b"||")) => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}

pub fn find_here_document(line: &[u8]) -> Option<usize> {
    let (mut index, mut quote, mut depth) = (0, 0, 0_u32);
    while index < line.len() {
        let byte = line[index];
        match byte {
            _ if quote != 0 => quote = if byte == quote { 0 } else { quote },
            b'"' | b'\'' => quote = byte,
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'<' if depth == 0 && line[index..].starts_with(b"<<<") => index += 2,
            b'<' if depth == 0 && at(line, index + 1) == b'<' => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}
