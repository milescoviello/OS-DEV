use alloc::format;
use alloc::vec::Vec;
use core::cmp::Ordering;

use documents::diff::{Kind, compare};
use shell::quote::unmarked;
use ulib::Color::*;

use super::super::words::{Words, lines};
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("cmp", Something, compare_lines),
    ("diff", Something, show_changes),
    ("paste", Something, join_lines),
    ("comm", Something, show_common),
    ("strings", Something, show_strings),
];

const FAILED: i32 = 2;

type Both = [Vec<u8>; 2];

fn read_both(shell: &mut Shell, mut words: Words, command: &str, usage: &str) -> Option<Both> {
    let (Some(first), Some(second)) = (words.next(), words.next()) else {
        say!(shell, usage);
        return None;
    };
    let texts = [shell.read(&first), shell.read(&second)];
    match texts {
        [Some(first), Some(second)] => Some([first, second]),
        [first_text, _] => {
            shell.no_file(command, if first_text.is_none() { &first } else { &second });
            None
        }
    }
}

fn pairs([first, second]: &Both) -> impl Iterator<Item = [&[u8]; 2]> {
    let (mut first, mut second) = (lines(first), lines(second));
    core::iter::from_fn(move || match (first.next(), second.next()) {
        (None, None) => None,
        (first, second) => Some([first.unwrap_or_default(), second.unwrap_or_default()]),
    })
}

fn compare_lines(shell: &mut Shell, rest: &[u8]) {
    let Some(both) = read_both(shell, Words(rest), "cmp", "usage: cmp <file1> <file2>\n") else {
        shell.status = FAILED;
        return;
    };
    match (1..).zip(pairs(&both)).find(|(_, [first, second])| first != second) {
        Some((number, [first, second])) => {
            say!(shell, format!("  line {number} differs:\n  < "), first, "\n  > ", second, "\n");
            shell.status = 1;
        }
        None => {
            say!(shell, "  files are identical\n");
            shell.status = 0;
        }
    }
}

fn show_changes(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let (Some(first), Some(second)) = (words.next(), words.next()) else {
        say!(shell, "usage: diff <file1> <file2>  (line edit: - removed, + added)\n");
        shell.status = FAILED;
        return;
    };
    let mut texts = Vec::new();
    for name in [first, second] {
        let Some(text) = shell.read(&name) else {
            say!(shell, "diff: ", name, ": no such file\n");
            shell.status = FAILED;
            return;
        };
        texts.push(text);
    }
    let changes = compare(&texts[0], &texts[1]);
    for change in &changes {
        let (color, mark) = match change.kind {
            Kind::Same => (Grey, "  "),
            Kind::Removed => (Red, "- "),
            Kind::Added => (Lime, "+ "),
        };
        shell.write_in(color, [mark.as_bytes(), change.text].concat());
        say!(shell, "\n");
    }
    let is_same = changes.iter().all(|change| change.kind == Kind::Same);
    if is_same {
        say!(shell, "(files are identical)\n");
    }
    shell.status = (!is_same).into();
}

fn join_lines(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let mut separator = b'\t';
    if words.take(b"-d")
        && let [byte, rest @ ..] = words.rest()
    {
        (separator, words.0) = (unmarked(&[*byte])[0], rest);
    }
    if let Some(both) = read_both(shell, words, "paste", "usage: paste [-dX] <file1> <file2>\n") {
        for [first, second] in pairs(&both) {
            say!(shell, "  ", first, [separator], second, "\n");
        }
    }
}

fn show_common(shell: &mut Shell, rest: &[u8]) {
    const USAGE: &str = "usage: comm <file1> <file2>  (sorted; < only-1, > only-2, = both)\n";
    let Some([first, second]) = read_both(shell, Words(rest), "comm", USAGE) else { return };
    let (mut first, mut second) = (lines(&first).peekable(), lines(&second).peekable());
    loop {
        let order = match (first.peek(), second.peek()) {
            (None, None) => return,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(first), Some(second)) => first.cmp(second),
        };
        let from_first = if order.is_le() { first.next() } else { None };
        let from_second = if order.is_ge() { second.next() } else { None };
        let mark = match order {
            Ordering::Less => "  < ",
            Ordering::Greater => "  > ",
            Ordering::Equal => "  = ",
        };
        say!(shell, mark, from_first.or(from_second).unwrap_or_default(), "\n");
    }
}

fn show_strings(shell: &mut Shell, rest: &[u8]) {
    const SHORTEST: usize = 4;
    super::text::each_file(shell, "strings", Words(rest), |shell, text| {
        let texts = text.split(|byte| !matches!(byte, b' '..=b'~'));
        for text in texts.filter(|text| text.len() >= SHORTEST) {
            say!(shell, "  ", text, "\n");
        }
    });
}
