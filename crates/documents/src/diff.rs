use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

/// The table of `compare` grows with the square of this.
const MOST_LINES: usize = 400;
const CONTEXT: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Same,
    Removed,
    Added,
}

impl Kind {
    pub fn mark(self) -> u8 {
        match self {
            Self::Same => b' ',
            Self::Removed => b'-',
            Self::Added => b'+',
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    pub kind: Kind,
    pub text: &'a [u8],
}

fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let without_end = text.strip_suffix(b"\n").unwrap_or(text);
    without_end.split(|&byte| byte == b'\n').filter(|_| !text.is_empty())
}

pub fn compare<'a>(before: &'a [u8], after: &'a [u8]) -> Vec<Line<'a>> {
    let [before, after] = [before, after].map(|text| lines(text).take(MOST_LINES).collect::<Vec<_>>());
    let row = after.len() + 1;
    let mut longest_common = vec![0_u16; (before.len() + 1) * row];
    for (i, a) in before.iter().enumerate().rev() {
        for (j, b) in after.iter().enumerate().rev() {
            let at = i * row + j;
            longest_common[at] = if a == b {
                longest_common[at + row + 1] + 1
            } else {
                longest_common[at + row].max(longest_common[at + 1])
            };
        }
    }

    let mut changes = Vec::with_capacity(before.len() + after.len());
    let (mut i, mut j) = (0, 0);
    while i < before.len() || j < after.len() {
        let kind = match (before.get(i), after.get(j)) {
            (Some(a), Some(b)) if a == b => Kind::Same,
            (Some(_), None) => Kind::Removed,
            (None, _) => Kind::Added,
            _ if longest_common[(i + 1) * row + j] >= longest_common[i * row + j + 1] => Kind::Removed,
            _ => Kind::Added,
        };
        changes.push(Line { kind, text: if kind == Kind::Added { after[j] } else { before[i] } });
        i += usize::from(kind != Kind::Added);
        j += usize::from(kind != Kind::Removed);
    }
    changes
}

fn is_near_change(changes: &[Line], at: usize) -> bool {
    let near = &changes[at.saturating_sub(CONTEXT)..changes.len().min(at + CONTEXT + 1)];
    near.iter().any(|line| line.kind != Kind::Same)
}

pub fn to_patch(changes: &[Line], [before, after]: [&[u8]; 2]) -> Vec<u8> {
    if changes.iter().all(|line| line.kind == Kind::Same) {
        return Vec::new();
    }
    let mut patch = [b"--- ", before, b"\n+++ ", after, b"\n"].concat();
    let shown: Vec<bool> = (0..changes.len()).map(|at| is_near_change(changes, at)).collect();
    let mut at = 0;
    let mut passed = [0, 0];
    for part in shown.chunk_by(|a, b| a == b) {
        let hunk = &changes[at..at + part.len()];
        at += part.len();
        let counts = [Kind::Added, Kind::Removed].map(|other| hunk.iter().filter(|line| line.kind != other).count());
        if part[0] {
            let start = |side: usize| passed[side] + usize::from(counts[side] > 0);
            let ranges = format!("@@ -{},{} +{},{} @@\n", start(0), counts[0], start(1), counts[1]);
            patch.extend_from_slice(ranges.as_bytes());
            for line in hunk {
                patch.push(line.kind.mark());
                patch.extend_from_slice(line.text);
                patch.push(b'\n');
            }
        }
        passed = [passed[0] + counts[0], passed[1] + counts[1]];
    }
    patch
}

fn first_line_of_hunk(line: &[u8]) -> Option<usize> {
    let range = line.strip_prefix(b"@@")?.trim_ascii_start();
    let range = range.strip_prefix(b"-").unwrap_or(range);
    let digits = range.iter().take_while(|byte| byte.is_ascii_digit());
    Some(digits.fold(0, |number: usize, digit| number.saturating_mul(10).saturating_add((digit - b'0').into())))
}

fn put_line(out: &mut Vec<u8>, line: &[u8]) {
    out.extend_from_slice(line);
    out.push(b'\n');
}

pub fn apply(text: &[u8], patch: &[u8]) -> Option<Vec<u8>> {
    let mut left = lines(text);
    let mut passed = 0;
    let mut out = Vec::new();
    let mut is_in_hunk = false;
    for line in lines(patch) {
        if let Some(start) = first_line_of_hunk(line) {
            is_in_hunk = true;
            while passed + 1 < start
                && let Some(line) = left.next()
            {
                put_line(&mut out, line);
                passed += 1;
            }
            continue;
        }
        match line.split_first().filter(|_| is_in_hunk) {
            Some((b'+', added)) => put_line(&mut out, added),
            Some((mark @ (b' ' | b'-'), expected)) => {
                let line = left.next().filter(|line| *line == expected)?;
                passed += 1;
                if *mark == b' ' {
                    put_line(&mut out, line);
                }
            }
            _ => is_in_hunk = false,
        }
    }
    left.for_each(|line| put_line(&mut out, line));
    Some(out)
}
