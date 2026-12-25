use alloc::vec::Vec;

use super::at;
use super::pattern::Pattern;

fn add_replacement(out: &mut Vec<u8>, replacement: &[u8], found: &[u8]) {
    let mut index = 0;
    while let Some(&byte) = replacement.get(index) {
        let next = at(replacement, index + 1);
        match byte {
            b'&' => out.extend_from_slice(found),
            b'\\' if next != 0 => {
                out.push(next);
                index += 1;
            }
            _ => out.push(byte),
        }
        index += 1;
    }
}

pub fn substitute(line: &[u8], pattern: &[u8], replacement: &[u8], everywhere: bool, ignores_case: bool) -> Vec<u8> {
    let is_at_start_only = pattern.starts_with(b"^");
    let pattern = Pattern::new(pattern, ignores_case);
    let mut out = Vec::new();
    let mut index = 0;
    let mut last_end = None;
    while !(is_at_start_only && index != 0)
        && let Some((start, end)) = pattern.find(line, index)
    {
        let is_empty = start == end;
        if is_empty && last_end == Some(start) {
            let Some(&byte) = line.get(index) else { break };
            out.push(byte);
            index += 1;
            continue;
        }
        out.extend_from_slice(&line[index..start]);
        add_replacement(&mut out, replacement, &line[start..end]);
        last_end = Some(end);
        index = end;
        if is_empty {
            let Some(&byte) = line.get(end) else { break };
            out.push(byte);
            index += 1;
        }
        if !everywhere {
            break;
        }
    }
    out.extend_from_slice(&line[index..]);
    out
}
