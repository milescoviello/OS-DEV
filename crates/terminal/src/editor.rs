use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ops::Range;

use crate::keys::{DOWN, INTERRUPT, LEFT, RIGHT, UP};
use crate::{BLANK, Cell, MOST_COLUMNS, Terminal};

const MOST_REMEMBERED: usize = 32;
const LONGEST_REMEMBERED: usize = 95;

const LINE_START: u8 = 0x01;
const DELETE: u8 = 0x04;
const LINE_END: u8 = 0x05;
const BACKSPACE: u8 = 0x08;
const TAB: u8 = b'\t';
const RUBOUT: u8 = 0x7F;
const CUT_AFTER: u8 = 0x8B;
const CLEAR_SCREEN: u8 = 0x8C;
const CUT_BEFORE: u8 = 0x95;
const CUT_WORD: u8 = 0x97;

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    More,
    WantsNames,
    Interrupted,
    Done,
}

pub struct History(VecDeque<([u8; LONGEST_REMEMBERED], usize)>);

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub fn lines(&self) -> impl Iterator<Item = &[u8]> {
        self.0.iter().map(|(line, len)| &line[..*len])
    }

    fn remember(&mut self, text: &[u8]) {
        if self.0.len() == MOST_REMEMBERED {
            self.0.pop_front();
        }
        if self.0.try_reserve(1).is_ok() {
            let len = text.len().min(LONGEST_REMEMBERED);
            let mut line = [0; LONGEST_REMEMBERED];
            line[..len].copy_from_slice(&text[..len]);
            self.0.push_back((line, len));
        }
    }
}

pub struct Editor {
    text: Vec<u8>,
    room: usize,
    at: usize,
    start: (usize, usize),
    recalled: usize,
}

struct Match<'a> {
    name: &'a [u8],
    shared: usize,
    count: usize,
}

fn is_match(name: &[u8], word: &[u8]) -> bool {
    name.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word))
}

/// The directories end in a slash, which only the one that is chosen gets.
fn find_match<'a>(names: &[&'a [u8]], word: &[u8]) -> Option<Match<'a>> {
    let mut matches = names.iter().filter(|name| is_match(name, word));
    let first = *matches.next()?;
    let whole = first.iter().position(|&byte| byte == b'/').unwrap_or(first.len());
    let (shared, count) = matches.fold((whole, 1), |(shared, count), name| {
        let same = first[..shared].iter().zip(*name).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        (same, count + 1)
    });
    Some(Match { name: first, shared, count })
}

impl Terminal {
    fn put_all(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&byte| self.put(byte));
    }

    fn go_back(&mut self, count: usize) {
        let place = (self.at.y * self.columns + self.at.x).saturating_sub(count);
        (self.at.y, self.at.x) = (place / self.columns, place % self.columns);
    }

    fn go_forward(&mut self, count: usize) {
        for _ in 0..count {
            self.at.x += 1;
            if self.at.x >= self.columns {
                self.at.x = 0;
                self.go_down();
            }
        }
        self.wraps_next = false;
    }

    fn take_back(&mut self, count: usize, start: (usize, usize)) {
        let since = (self.at.y * self.columns + self.at.x).saturating_sub(start.1 * self.columns + start.0);
        for _ in 0..count.min(since) {
            self.go_back(1);
            let (x, y) = (self.at.x, self.at.y);
            self.line_mut(y)[x] = BLANK;
        }
        self.wraps_next = false;
    }

    /// Only the glyph and its colour move, as the text that programs draw here has no background.
    fn move_line_to_top(&mut self, start: usize) -> usize {
        let lines = self.at.y.saturating_sub(start);
        for row in 0..self.lines {
            for x in 0..self.columns {
                let from = if row <= lines { self.line(start + row).get(x).copied() } else { None };
                let cell = &mut self.line_mut(row)[x];
                *cell = Cell { background: cell.background, ..from.unwrap_or(BLANK) };
            }
        }
        self.at.y = lines;
        self.look_at_newest();
        0
    }
}

impl Editor {
    pub fn new(terminal: &mut Terminal, history: &History, room: usize) -> Option<Self> {
        terminal.prepare()?;
        let start = (terminal.at.x, terminal.at.y);
        Some(Self { text: Vec::new(), room, at: 0, start, recalled: history.0.len() })
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }

    fn insert(&mut self, at: usize, byte: u8) -> bool {
        let has_room = self.text.len() + 1 < self.room && self.text.try_reserve(1).is_ok();
        if has_room {
            self.text.insert(at, byte);
        }
        has_room
    }

    fn go_to_end(&mut self, terminal: &mut Terminal) {
        terminal.go_forward(self.text.len() - self.at);
        self.at = self.text.len();
    }

    fn cut(&mut self, terminal: &mut Terminal, part: Range<usize>, at: usize) {
        let len = self.text.len();
        terminal.go_back(self.at);
        self.text.drain(part);
        terminal.put_all(&self.text);
        (self.text.len()..len).for_each(|_| terminal.put(b' '));
        terminal.go_back(len - at);
        self.at = at;
    }

    fn delete_here(&mut self, terminal: &mut Terminal) {
        self.text.remove(self.at);
        terminal.put_all(&self.text[self.at..]);
        terminal.put(b' ');
        terminal.go_back(self.text.len() - self.at + 1);
    }

    fn recall(&mut self, terminal: &mut Terminal, history: &History, index: usize) {
        self.recalled = index;
        self.go_to_end(terminal);
        terminal.take_back(self.text.len(), self.start);
        self.text.clear();
        for &byte in history.lines().nth(index).unwrap_or_default() {
            let len = self.text.len();
            if self.insert(len, byte) {
                terminal.put(byte);
            }
        }
        self.at = self.text.len();
    }

    fn start_of_word(&self) -> usize {
        let word = |byte: &u8| *byte != b' ';
        let before = &self.text[..self.at];
        let blanks = before.iter().rposition(word).map_or(0, |last| last + 1);
        before[..blanks].iter().rposition(|byte| !word(byte)).map_or(0, |last| last + 1)
    }

    pub fn take(&mut self, terminal: &mut Terminal, history: &mut History, key: u8) -> Step {
        if terminal.prepare().is_none() {
            return Step::More;
        }
        let len = self.text.len();
        let key = match key {
            0x81 => LINE_START,
            0x82 => LEFT,
            0x84 => DELETE,
            0x85 => LINE_END,
            0x86 => RIGHT,
            0x88 => BACKSPACE,
            0x8E => DOWN,
            0x90 => UP,
            key => key,
        };
        match key {
            INTERRUPT => {
                self.go_to_end(terminal);
                terminal.put_all(b"^C\n");
                self.text.clear();
                return Step::Interrupted;
            }
            CUT_AFTER => self.cut(terminal, self.at..len, self.at),
            CUT_BEFORE => self.cut(terminal, 0..self.at, 0),
            CUT_WORD => {
                let start = self.start_of_word();
                self.cut(terminal, start..self.at, start);
            }
            CLEAR_SCREEN => self.start.1 = terminal.move_line_to_top(self.start.1),
            0x80.. => {}
            b'\n' | b'\r' => {
                self.go_to_end(terminal);
                if len > 0 {
                    history.remember(&self.text);
                }
                terminal.put(b'\n');
                if self.text.try_reserve(1).is_ok() {
                    self.text.push(b'\n');
                }
                return Step::Done;
            }
            BACKSPACE | RUBOUT if self.at > 0 => {
                self.at -= 1;
                terminal.go_back(1);
                self.delete_here(terminal);
            }
            DELETE if self.at < len => self.delete_here(terminal),
            LEFT if self.at > 0 => {
                terminal.go_back(1);
                self.at -= 1;
            }
            RIGHT if self.at < len => {
                terminal.go_forward(1);
                self.at += 1;
            }
            LINE_START => {
                terminal.go_back(self.at);
                self.at = 0;
            }
            LINE_END if self.at < len => self.go_to_end(terminal),
            UP if self.recalled > 0 => self.recall(terminal, history, self.recalled - 1),
            DOWN if self.recalled < history.0.len() => self.recall(terminal, history, self.recalled + 1),
            TAB => {
                self.go_to_end(terminal);
                return Step::WantsNames;
            }
            b' '..RUBOUT if self.insert(self.at, key) => {
                terminal.put_all(&self.text[self.at..]);
                self.at += 1;
                terminal.go_back(self.text.len() - self.at);
            }
            _ => {}
        }
        Step::More
    }

    fn add(&mut self, terminal: &mut Terminal, bytes: &[u8]) {
        for &byte in bytes {
            let len = self.text.len();
            if self.insert(len, byte) {
                terminal.put(byte);
            }
        }
        self.at = self.text.len();
    }

    pub fn complete(&mut self, terminal: &mut Terminal, names: &[&[u8]]) {
        let start = self.text.iter().rposition(|&byte| byte == b' ').map_or(0, |last| last + 1);
        let word = &self.text[start..];
        if self.text.is_empty() || word.contains(&b'/') {
            return;
        }
        let Some(found) = find_match(names, word) else { return };
        if found.shared > word.len() {
            terminal.take_back(word.len(), self.start);
            self.text.truncate(start);
            self.add(terminal, &found.name[..found.shared]);
            if found.count == 1 {
                let is_directory = found.name.get(found.shared) == Some(&b'/');
                self.add(terminal, if is_directory { b"/" } else { b" " });
            }
        } else if found.count > 1 {
            self.show_matches(terminal, names, start);
        }
    }

    fn show_matches(&mut self, terminal: &mut Terminal, names: &[&[u8]], start: usize) {
        let mut prompt = [BLANK; MOST_COLUMNS];
        let prompt = &mut prompt[..self.start.0.min(terminal.columns)];
        prompt.copy_from_slice(&terminal.line(self.start.1)[..prompt.len()]);
        terminal.put(b'\n');
        for name in names.iter().filter(|name| is_match(name, &self.text[start..])) {
            terminal.put_all(name);
            terminal.put_all(b"  ");
        }
        terminal.put(b'\n');
        let color = terminal.at.pen.color;
        for cell in prompt {
            terminal.at.pen.color = cell.color;
            terminal.put(cell.glyph);
        }
        terminal.at.pen.color = color;
        self.start = (terminal.at.x, terminal.at.y);
        terminal.put_all(&self.text);
    }
}
