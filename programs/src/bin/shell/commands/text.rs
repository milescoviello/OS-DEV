use alloc::format;
use alloc::vec::Vec;
use core::cmp::Ordering;

use shell::quote::unmarked;
use shell::sed::substitute;
use shell::text::{byte_set, sort_field, sort_number};
use ulib::files;

use super::super::words::{Words, lines};
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("head", Something, head),
    ("tail", Something, tail),
    ("nl", Something, number_lines),
    ("tac", Something, reverse_lines),
    ("uniq", Something, unique),
    ("seq", Something, sequence),
    ("sort", Something, sort),
    ("tr", Something, translate),
    ("sed", Something, replace),
];

struct Part {
    count: usize,
    is_bytes: bool,
}

fn part(words: &mut Words) -> Part {
    const USUAL: usize = 20;
    let is_bytes = words.take(b"-c");
    let has_count =
        is_bytes || words.take(b"-n") || matches!(words.rest(), [b'-', b'0'..=b'9', ..]) && words.take(b"-");
    let count = if has_count { words.digits() } else { None };
    let count = count.and_then(|count| usize::try_from(count).ok()).filter(|&count| count > 0);
    Part { count: count.unwrap_or(USUAL), is_bytes }
}

pub fn each_file(shell: &mut Shell, command: &str, mut words: Words, show: impl Fn(&mut Shell, &[u8])) {
    let mut others = words;
    let has_many = others.marked().is_some() && others.marked().is_some();
    if words.is_empty() {
        say!(shell, "usage: ", command, " <file>...\n");
    }
    while let Some(name) = words.next() {
        let Some(text) = shell.read_or_complain(command, &name) else { continue };
        if has_many {
            say!(shell, "==> ", name, " <==\n");
        }
        show(shell, &text);
    }
}

fn head(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let Part { count, is_bytes } = part(&mut words);
    each_file(shell, "head", words, |shell, text| {
        let len = if is_bytes {
            count.min(text.len())
        } else {
            text.split_inclusive(|&byte| byte == b'\n').take(count).map(<[u8]>::len).sum()
        };
        say!(shell, text[..len]);
        if len < text.len() && !shell.is_captured() {
            say!(shell, "...\n");
        }
    });
}

fn tail(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let Part { count, is_bytes } = part(&mut words);
    each_file(shell, "tail", words, |shell, text| {
        let len = if is_bytes {
            count.min(text.len())
        } else {
            text.split_inclusive(|&byte| byte == b'\n').rev().take(count).map(<[u8]>::len).sum()
        };
        say!(shell, text[text.len() - len..]);
    });
}

fn number_lines(shell: &mut Shell, name: &[u8]) {
    let Some(text) = shell.read_or_complain("nl", name) else { return };
    for (number, line) in (1..).zip(lines(&text)) {
        say!(shell, format!("  {number}  "), line, "\n");
    }
}

fn reverse_lines(shell: &mut Shell, name: &[u8]) {
    let Some(text) = shell.read_or_complain("tac", name) else { return };
    for line in lines(&text).rev() {
        say!(shell, line, "\n");
    }
}

fn unique(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let flags = words.flags(b"cdu");
    let Some(text) = shell.read_or_complain("uniq", words.rest()) else { return };
    let lines: Vec<_> = lines(&text).collect();
    for same in lines.chunk_by(|one, other| one == other) {
        let is_wanted = match same.len() {
            1 => !flags.contains(&b'd'),
            _ => flags.contains(&b'd') || !flags.contains(&b'u'),
        };
        if is_wanted {
            let count = if flags.contains(&b'c') { format!("  {} ", same.len()) } else { "".into() };
            say!(shell, count, same[0], "\n");
        }
    }
}

fn sequence(shell: &mut Shell, rest: &[u8]) {
    const MOST: usize = 1_000_000;
    let mut words = Words(rest);
    let numbers: Vec<_> = core::iter::from_fn(|| words.number()).take(3).collect();
    let (first, step, last) = match numbers[..] {
        [last] => (1, 1, last),
        [first, last] => (first, 1, last),
        [first, step, last] if step != 0 => (first, step, last),
        _ => return say!(shell, "usage: seq [first [incr]] last\n"),
    };
    let values = core::iter::successors(Some(first), |value: &i64| value.checked_add(step));
    for value in values.take_while(|&value| if step > 0 { value <= last } else { value >= last }).take(MOST) {
        say!(shell, format!("{value}\n"));
    }
}

#[derive(Default)]
struct Order {
    is_reversed: bool,
    is_by_number: bool,
    is_unique: bool,
    ignores_case: bool,
    field: Option<u32>,
    separator: Option<u8>,
}

impl Order {
    fn parse(words: &mut Words) -> Self {
        let mut order = Self::default();
        loop {
            if words.take(b"-k") {
                order.field = Some(words.digits().and_then(|field| u32::try_from(field).ok()).unwrap_or(0).max(1));
            } else if words.take(b"-t") {
                if let [separator, rest @ ..] = words.rest() {
                    (order.separator, words.0) = (Some(*separator), rest);
                }
            } else {
                let is_other = |flag: &u8| !matches!(flag, b'k' | b't');
                let mut next = *words;
                let is_flag = matches!(next.marked(), Some([b'-', letters @ ..])
                    if !letters.is_empty() && letters.iter().all(|flag| is_other(flag) && b"rnuf".contains(flag)));
                if !is_flag {
                    return order;
                }
                let flags = words.marked().unwrap_or_default();
                order.is_reversed |= flags.contains(&b'r');
                order.is_by_number |= flags.contains(&b'n');
                order.is_unique |= flags.contains(&b'u');
                order.ignores_case |= flags.contains(&b'f');
            }
        }
    }

    fn compare(&self, one: &[u8], other: &[u8]) -> Ordering {
        let key = |line| self.field.map_or(line, |field| sort_field(line, field, self.separator));
        let (one, other) = (key(one), key(other));
        let order = if self.is_by_number {
            sort_number(one).cmp(&sort_number(other))
        } else if self.ignores_case {
            let fold = |line: &[u8]| line.to_ascii_lowercase();
            fold(one).cmp(&fold(other))
        } else {
            one.cmp(other)
        };
        if self.is_reversed { order.reverse() } else { order }
    }

    fn is_same(&self, one: &[u8], other: &[u8]) -> bool {
        if self.ignores_case { one.eq_ignore_ascii_case(other) } else { one == other }
    }
}

fn sort(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let order = Order::parse(&mut words);
    let Some(text) = shell.read_or_complain("sort", words.rest()) else { return };
    let mut lines: Vec<_> = lines(&text).collect();
    lines.sort_by(|one, other| order.compare(one, other));
    if order.is_unique {
        lines.dedup_by(|line, before| order.is_same(line, before));
    }
    for line in lines {
        say!(shell, line, "\n");
    }
}

fn take_set(words: &mut Words) -> Vec<u8> {
    const MOST: usize = 128;
    let (set, len) = byte_set(words.rest(), MOST);
    words.0 = &words.0[len..];
    unmarked(&set)
}

fn translate(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let deletes = words.take(b"-d ");
    let squeezes = !deletes && words.take(b"-s ");
    let first = take_set(&mut words);
    if deletes || squeezes {
        let Some(mut text) = shell.read_or_complain("tr", words.rest()) else { return };
        if deletes {
            text.retain(|byte| !first.contains(byte));
        } else {
            text.dedup_by(|byte, before| byte == before && first.contains(byte));
        }
        return say!(shell, text);
    }
    let second = take_set(&mut words);
    let text = shell.read(words.rest());
    let (Some(mut text), Some(&last), false) = (text, second.last(), first.is_empty()) else {
        const USAGE: &str =
            "usage: tr SET1 SET2 FILE  |  tr -d SET FILE  |  tr -s SET FILE   (SETs: chars or a-z ranges)\n";
        return say!(shell, USAGE);
    };
    for byte in &mut text {
        if let Some(index) = first.iter().position(|wanted| wanted == byte) {
            *byte = second.get(index).copied().unwrap_or(last);
        }
    }
    say!(shell, text);
}

fn take_part(script: &mut &[u8], delimiter: u8, drops_backslash: bool) -> Vec<u8> {
    let mut part = Vec::new();
    loop {
        match **script {
            [b'\\', next, ..] => {
                if !(drops_backslash && next == delimiter) {
                    part.push(b'\\');
                }
                part.push(next);
                *script = &script[2..];
            }
            [byte, ..] => {
                *script = &script[1..];
                if byte == delimiter {
                    return part;
                }
                part.push(byte);
            }
            [] => return part,
        }
    }
}

fn replace(shell: &mut Shell, rest: &[u8]) {
    const SHORTEST: usize = 4;
    let mut words = Words(rest);
    let changes_file = matches!(words.rest(), b"-i" | [b'-', b'i', b' ', ..]) && words.take(b"-i");
    let script = words.next().unwrap_or_default();
    let name = unmarked(super::super::words::trim_end(words.rest()));
    if !script.starts_with(b"s") || script.len() < SHORTEST {
        say!(shell, "usage: sed [-i] 's/RE/REPL/[gi]' [file]   (-i edits in place; RE: ^ $ . * [..] \\)\n");
        shell.status = 2;
        return;
    }
    if changes_file && name.is_empty() {
        say!(shell, "sed: -i needs a file\n");
        shell.status = 2;
        return;
    }
    let (delimiter, mut script) = (script[1], &script[2..]);
    let pattern = take_part(&mut script, delimiter, true);
    let replacement = take_part(&mut script, delimiter, false);
    let is_everywhere = script.contains(&b'g') && !pattern.starts_with(b"^");
    let ignores_case = script.iter().any(|flag| matches!(flag, b'i' | b'I'));
    let Some(text) = shell.read_or_complain("sed", &name) else {
        shell.status = 2;
        return;
    };
    let mut out = Vec::new();
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        let (line, end) = line.strip_suffix(b"\n").map_or((line, &b""[..]), |line| (line, b"\n"));
        out.extend(substitute(line, &pattern, &replacement, is_everywhere, ignores_case));
        out.extend_from_slice(end);
    }
    if !changes_file {
        say!(shell, out);
    } else if !files::write(&name, &out) {
        shell.error("sed: cannot write: ");
        say!(shell, name, "\n");
        shell.status = 2;
    }
}
