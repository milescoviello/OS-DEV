use alloc::collections::VecDeque;
use alloc::format;
use alloc::vec::Vec;
use core::ops::RangeInclusive;

use shell::pattern::Pattern;
use shell::quote::unmarked;
use shell::text::is_selected;

use super::super::line::PIPE_FILE;
use super::super::words::Words;
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] =
    &[("grep", Something, search), ("wc", Something, count), ("cut", Something, cut), ("fold", Something, fold)];

#[derive(Default)]
struct Search {
    patterns: Vec<Vec<u8>>,
    flags: Vec<u8>,
    lines_before: usize,
    lines_after: usize,
}

impl Search {
    fn parse(words: &mut Words) -> Self {
        const MOST_LINES: i64 = 16;
        let mut search = Self::default();
        loop {
            match words.rest() {
                [b'-', b'-'] | [b'-', b'-', b' ', ..] => {
                    words.take(b"--");
                    break;
                }
                [b'-', b'e'] | [b'-', b'e', b' ', ..] => {
                    words.take(b"-e");
                    search.patterns.push(words.next().unwrap_or_default());
                }
                [b'-', which @ (b'A' | b'B' | b'C'), b' ' | b'0'..=b'9', ..] => {
                    words.0 = &words.0[2..];
                    let count = words.digits().unwrap_or(0).min(MOST_LINES) as usize;
                    if *which != b'B' {
                        search.lines_after = count;
                    }
                    if *which != b'A' {
                        search.lines_before = count;
                    }
                }
                _ => {
                    let flags = words.flags(b"incvlowqx");
                    if flags.is_empty() {
                        break;
                    }
                    search.flags.extend(flags);
                }
            }
        }
        if search.patterns.is_empty() {
            search.patterns.extend(words.next());
        }
        search
    }

    fn has(&self, flag: u8) -> bool {
        self.flags.contains(&flag)
    }

    fn patterns(&self) -> impl Iterator<Item = Pattern<'_>> {
        self.patterns.iter().map(|pattern| Pattern::new(pattern, self.has(b'i')))
    }

    fn is_in(&self, line: &[u8]) -> bool {
        self.patterns().any(|pattern| {
            if self.has(b'x') {
                pattern.is_whole(line)
            } else if self.has(b'w') {
                pattern.is_word_in(line)
            } else {
                pattern.is_in(line)
            }
        })
    }

    fn find(&self, line: &[u8], first: usize) -> Option<(usize, usize)> {
        let found = self.patterns().filter_map(|pattern| pattern.find(line, first));
        found.min_by_key(|&(start, end)| (start, usize::MAX - end))
    }
}

struct Found<'a> {
    shell: &'a mut Shell,
    name: &'a [u8],
    has_many_files: bool,
    has_numbers: bool,
}

impl Found<'_> {
    fn show(&mut self, number: usize, text: &[u8], separator: char) {
        if self.has_many_files {
            say!(self.shell, self.name);
        }
        if self.has_many_files && self.has_numbers {
            say!(self.shell, format!("{separator}"));
        }
        if self.has_numbers {
            say!(self.shell, format!("{number}"));
        }
        let has_start = self.has_many_files || self.has_numbers;
        say!(self.shell, if has_start { format!("{separator} ") } else { "  ".into() }, text, "\n");
    }
}

fn search_file(search: &Search, text: &[u8], found: &mut Found) -> usize {
    let is_silent = search.has(b'c') || search.has(b'l');
    let (mut hits, mut last_shown, mut still_after) = (0, 0, 0);
    let mut before = VecDeque::new();
    for (number, line) in (1..).zip(text.split(|&byte| byte == b'\n')) {
        let is_in = search.is_in(line);
        let is_hit = is_in != search.has(b'v');
        if search.has(b'q') {
            if is_hit {
                return 1;
            }
            continue;
        }
        if search.has(b'o') {
            hits += usize::from(is_in);
            let mut index = 0;
            while is_in
                && !is_silent
                && let Some((start, end)) = search.find(line, index)
            {
                if end > start {
                    found.show(number, &line[start..end], ':');
                    index = end;
                } else if index < line.len() {
                    index += 1;
                } else {
                    break;
                }
            }
        } else if is_hit {
            hits += 1;
            if search.has(b'l') {
                let name = if found.name == PIPE_FILE { b"(standard input)" } else { found.name };
                say!(found.shell, name, "\n");
                return hits;
            }
            if !is_silent {
                for &(number, line) in before.iter().filter(|(number, _)| *number > last_shown) {
                    found.show(number, line, '-');
                }
                found.show(number, line, ':');
                last_shown = number;
                still_after = search.lines_after;
            }
        } else if still_after > 0 && !search.has(b'c') {
            found.show(number, line, '-');
            last_shown = number;
            still_after -= 1;
        }
        if search.lines_before > 0 {
            if before.len() == search.lines_before {
                before.pop_front();
            }
            before.push_back((number, line));
        }
    }
    hits
}

fn search(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let search = Search::parse(&mut words);
    if search.patterns.is_empty() || words.is_empty() {
        const USAGE: &str =
            "usage: grep [-incvlo] [-e pat] [-A/B/C N]... <pattern> <file>...  (regex: ^ $ . * [..] \\)\n";
        say!(shell, USAGE);
        shell.status = 1;
        return;
    }
    let mut others = words;
    let has_many_files = others.marked().is_some() && others.marked().is_some();
    let mut hits = 0;
    while let Some(name) = words.next() {
        let Some(text) = shell.read_or_complain("grep", &name) else { continue };
        let has_numbers = search.has(b'n');
        hits +=
            search_file(&search, &text, &mut Found { shell: &mut *shell, name: &name, has_many_files, has_numbers });
        if hits > 0 && search.has(b'q') {
            break;
        }
    }
    if search.has(b'q') || search.has(b'l') {
    } else if search.has(b'c') {
        say!(shell, format!("  {hits}\n"));
    } else if hits == 0 && !shell.is_captured() {
        say!(shell, "  (no matches)\n");
    }
    shell.status = (hits == 0).into();
}

#[derive(Clone, Copy, Default)]
struct Counts {
    lines: usize,
    words: usize,
    bytes: usize,
    longest: usize,
}

impl Counts {
    fn of(text: &[u8]) -> Self {
        let is_space = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
        Self {
            lines: text.iter().filter(|&&byte| byte == b'\n').count(),
            words: text.split(is_space).filter(|word| !word.is_empty()).count(),
            bytes: text.len(),
            longest: text.split(|&byte| byte == b'\n').map(<[u8]>::len).max().unwrap_or(0),
        }
    }

    fn show(self, shell: &mut Shell, flags: &[u8]) {
        let parts = [
            (b'l', "lines", self.lines),
            (b'w', "words", self.words),
            (b'c', "bytes", self.bytes),
            (b'L', "longest", self.longest),
        ];
        for (flag, name, count) in parts {
            if flags.contains(&flag) {
                say!(shell, format!("  {name} {count}"));
            }
        }
    }
}

fn count(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let mut flags = words.flags(b"lwcL");
    if flags.is_empty() {
        flags.extend(b"lwc");
    }
    let (mut all, mut files) = (Counts::default(), 0);
    while let Some(name) = words.next() {
        let Some(text) = shell.read_or_complain("wc", &name) else { continue };
        let counts = Counts::of(&text);
        counts.show(shell, &flags);
        if name != PIPE_FILE {
            say!(shell, "  ", name);
        }
        say!(shell, "\n");
        files += 1;
        all = Counts {
            lines: all.lines + counts.lines,
            words: all.words + counts.words,
            bytes: all.bytes + counts.bytes,
            longest: all.longest.max(counts.longest),
        };
    }
    if files > 1 {
        all.show(shell, &flags);
        say!(shell, "  total\n");
    }
    if files == 0 {
        say!(shell, "usage: wc [-lwc] <file>...\n");
    }
}

fn ranges(words: &mut Words) -> Vec<RangeInclusive<u32>> {
    let number = |value: i64| u32::try_from(value).unwrap_or(u32::MAX);
    let mut ranges = Vec::new();
    loop {
        let is_digit = |words: &Words| words.0.first().is_some_and(u8::is_ascii_digit);
        let first = if is_digit(words) { words.digits() } else { None }.map_or(0, number);
        let last = match words.0 {
            [b'-', rest @ ..] => {
                words.0 = rest;
                if is_digit(words) { words.digits().map_or(0, number) } else { u32::MAX }
            }
            _ => first,
        };
        ranges.push(first.max(1)..=last);
        match words.0 {
            [b',', rest @ ..] => words.0 = rest,
            _ => return ranges,
        }
    }
}

fn cut(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let (mut selected, mut is_by_field, mut separator) = (Vec::new(), false, b'\t');
    while let [b'-', flag, rest @ ..] = words.rest() {
        words.0 = rest;
        match flag {
            b'c' | b'f' => (selected, is_by_field) = (ranges(&mut words), *flag == b'f'),
            b'd' => {
                if let [byte, rest @ ..] = rest {
                    (separator, words.0) = (unmarked(&[*byte])[0], rest);
                }
            }
            _ => break,
        }
    }
    if selected.is_empty() {
        const USAGE: &str =
            "usage: cut -cLIST <file>  |  cut -fLIST [-dX] <file>   (LIST: N, N-M, or 1,3-5; fields default to tab)\n";
        return say!(shell, USAGE);
    }
    let Some(text) = shell.read_or_complain("cut", words.rest()) else { return };
    for line in super::super::words::lines(&text) {
        let mut out = Vec::new();
        if is_by_field {
            for (number, field) in (1..).zip(line.split(|&byte| byte == separator)) {
                if is_selected(&selected, number) {
                    if !out.is_empty() {
                        out.push(separator);
                    }
                    out.extend_from_slice(field);
                }
            }
        } else {
            out.extend((1..).zip(line).filter(|&(number, _)| is_selected(&selected, number)).map(|(_, byte)| byte));
        }
        say!(shell, out, "\n");
    }
}

fn fold(shell: &mut Shell, rest: &[u8]) {
    const USUAL: i64 = 60;
    const WIDEST: i64 = 200;
    let mut words = Words(rest);
    words.take(b"-w");
    let width = words.digits().filter(|&width| width > 0).unwrap_or(USUAL).min(WIDEST) as usize;
    let Some(text) = shell.read_or_complain("fold", words.rest()) else { return };
    for line in text.split_inclusive(|&byte| byte == b'\n') {
        for part in line.chunks(width) {
            say!(shell, part);
            if !part.ends_with(b"\n") {
                say!(shell, "\n");
            }
        }
    }
}
