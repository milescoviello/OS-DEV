use alloc::vec::Vec;
use core::ops::Range;

use crate::history::{Change, History, Kind};

pub const LARGEST: usize = 262_143;
const INDENT: usize = 4;

#[derive(Default)]
pub struct Document {
    pub text: Vec<u8>,
    pub cursor: usize,
    pub mark: Option<usize>,
    pub is_changed: bool,
    pub is_read_only: bool,
    wanted_column: Option<usize>,
    history: History,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
}

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

impl Document {
    pub fn new(text: Vec<u8>) -> Self {
        Self { cursor: text.len(), is_read_only: text.len() >= LARGEST, text, ..Self::default() }
    }

    pub fn line_start(&self, at: usize) -> usize {
        self.text[..at].iter().rposition(|&byte| byte == b'\n').map_or(0, |end| end + 1)
    }

    pub fn line_end(&self, at: usize) -> usize {
        self.text[at..].iter().position(|&byte| byte == b'\n').map_or(self.text.len(), |len| at + len)
    }

    pub fn selection(&self) -> Option<Range<usize>> {
        let mark = self.mark?;
        let (start, end) = (mark.min(self.cursor), mark.max(self.cursor).min(self.text.len()));
        (start < end).then_some(start..end)
    }

    fn put(&mut self, at: usize, byte: u8) {
        if self.text.len() < LARGEST {
            self.history.record(at, byte, Kind::Insert);
            self.text.insert(at, byte);
        }
    }

    fn remove(&mut self, at: usize, kind: Kind) {
        let byte = self.text.remove(at);
        self.history.record(at, byte, kind);
    }

    pub fn insert(&mut self, byte: u8) {
        if !self.is_read_only && self.text.len() < LARGEST {
            self.put(self.cursor, byte);
            self.cursor += 1;
            self.touch();
        }
    }

    fn touch(&mut self) {
        self.mark = None;
        self.is_changed = true;
    }

    pub fn delete_before(&mut self) {
        if !self.is_read_only && self.cursor > 0 {
            self.cursor -= 1;
            self.remove(self.cursor, Kind::DeleteBefore);
            self.touch();
        }
    }

    pub fn delete_after(&mut self) {
        if !self.is_read_only && self.cursor < self.text.len() {
            self.remove(self.cursor, Kind::DeleteAfter);
            self.touch();
        }
    }

    fn put_back(&mut self, change: Change) {
        if self.text.len() < LARGEST {
            self.text.insert(change.at, change.byte);
        }
    }

    pub fn undo(&mut self) {
        for change in self.history.take_back() {
            match change.kind {
                Kind::Insert => _ = self.text.remove(change.at),
                _ => self.put_back(change),
            }
            self.cursor = change.at + usize::from(change.kind == Kind::DeleteBefore);
            self.is_changed = true;
        }
    }

    pub fn redo(&mut self) {
        for change in self.history.take_again() {
            match change.kind {
                Kind::Insert => self.put_back(change),
                _ => _ = self.text.remove(change.at),
            }
            self.cursor = change.at + usize::from(change.kind == Kind::Insert);
            self.is_changed = true;
        }
    }

    pub fn break_line(&mut self) {
        const DEEPEST: usize = 63;
        let line = &self.text[self.line_start(self.cursor)..self.cursor];
        let indent: Vec<u8> = line.iter().copied().take_while(|&byte| is_blank(byte)).take(DEEPEST).collect();
        let last = line.iter().rfind(|&&byte| !is_blank(byte));
        let extra = if matches!(last, Some(b'{' | b'(' | b'[')) { INDENT } else { 0 };
        self.insert(b'\n');
        indent.into_iter().chain(core::iter::repeat_n(b' ', extra)).for_each(|byte| self.insert(byte));
        self.history.end_group();
    }

    fn indent_at_most(&self, line: usize) -> usize {
        match self.text.get(line) {
            Some(b'\t') => 1,
            _ => self.text[line..].iter().take(INDENT).take_while(|&&byte| byte == b' ').count(),
        }
    }

    pub fn close_brace(&mut self) {
        let before = self.history.count();
        let line = &self.text[self.line_start(self.cursor)..self.cursor];
        if !self.is_read_only && self.text.len() < LARGEST && line.iter().all(|&byte| is_blank(byte)) {
            let spaces = line.iter().rev().take(INDENT).take_while(|&&byte| byte == b' ').count();
            for _ in 0..if line.last() == Some(&b'\t') { 1 } else { spaces } {
                self.cursor -= 1;
                self.remove(self.cursor, Kind::DeleteAfter);
            }
        }
        self.insert(b'}');
        self.history.join_since(before);
    }

    pub fn tab(&mut self) {
        let has_lines = self.selection().is_some_and(|selection| self.text[selection].contains(&b'\n'));
        if has_lines {
            return self.shift_lines(true);
        }
        let column = self.cursor - self.line_start(self.cursor);
        (0..INDENT - column % INDENT).for_each(|_| self.insert(b' '));
    }

    pub fn dedent(&mut self) {
        self.shift_lines(false);
    }

    fn shift_lines(&mut self, is_to_the_right: bool) {
        if self.is_read_only {
            return;
        }
        let selection = self.selection().unwrap_or(self.cursor..self.cursor);
        let first = self.line_start(selection.start);
        let before = self.history.count();
        let (old_mark, old_cursor) = (self.mark, self.cursor);
        let mut line = self.line_start(selection.end.saturating_sub(1).max(first));
        loop {
            let added = if is_to_the_right { INDENT } else { 0 };
            let removed = if is_to_the_right { 0 } else { self.indent_at_most(line) };
            (0..added).for_each(|_| self.put(line, b' '));
            (0..removed).for_each(|_| self.remove(line, Kind::DeleteAfter));
            let moved = |now: usize, old: usize| now + added - removed.min(old - line);
            if let Some(old) = old_mark.filter(|&old| old > line) {
                self.mark = self.mark.map(|mark| moved(mark, old));
            }
            if old_cursor >= line {
                self.cursor = moved(self.cursor, old_cursor);
            }
            if line <= first {
                break;
            }
            line = self.line_start(line - 1);
        }
        self.cursor = self.cursor.min(self.text.len());
        self.is_changed = true;
        self.history.join_since(before);
        self.history.end_group();
    }

    fn line_with_end(&self) -> Range<usize> {
        self.line_start(self.cursor)..(self.line_end(self.cursor) + 1).min(self.text.len())
    }

    pub fn copy(&mut self) -> &[u8] {
        let range = self.selection();
        if range.is_some() {
            self.mark = None;
        }
        &self.text[range.unwrap_or_else(|| self.line_with_end())]
    }

    pub fn cut(&mut self) -> Vec<u8> {
        if self.is_read_only {
            return Vec::new();
        }
        let range = self.selection().unwrap_or_else(|| self.line_with_end());
        let text = self.text[range.clone()].to_vec();
        self.cursor = range.start;
        range.for_each(|_| self.delete_after());
        self.history.end_group();
        text
    }

    pub fn paste(&mut self, text: &[u8]) {
        text.iter().for_each(|&byte| self.insert(byte));
        self.history.end_group();
    }

    pub fn forget_column(&mut self) {
        self.wanted_column = None;
    }

    pub fn move_line(&mut self, way: Way) {
        let start = self.line_start(self.cursor);
        let column = *self.wanted_column.get_or_insert(self.cursor - start);
        let line = match way {
            Way::Up if start > 0 => self.line_start(start - 1),
            Way::Down if self.line_end(self.cursor) < self.text.len() => self.line_end(self.cursor) + 1,
            _ => return,
        };
        self.cursor = self.line_end(line).min(line + column);
    }

    pub fn move_to_line(&mut self, number: usize) {
        let ends = self.text.iter().enumerate().filter(|&(_, &byte)| byte == b'\n').map(|(at, _)| at + 1);
        if number > 0 {
            self.cursor = core::iter::once(0).chain(ends).nth(number - 1).unwrap_or(self.text.len());
        }
    }

    pub fn find(&self, wanted: &[u8], start: usize) -> Option<usize> {
        if wanted.is_empty() {
            return None;
        }
        let rest = self.text.get(start..)?;
        rest.windows(wanted.len()).position(|part| part == wanted).map(|at| start + at)
    }

    pub fn replace_all(&mut self, wanted: &[u8], by: &[u8]) -> usize {
        let before = self.history.count();
        let (mut count, mut start) = (0, 0);
        while !self.is_read_only
            && let Some(at) = self.find(wanted, start)
            && self.text.len() - wanted.len() + by.len() <= LARGEST
        {
            self.cursor = at;
            wanted.iter().for_each(|_| self.delete_after());
            by.iter().for_each(|&byte| self.insert(byte));
            start = at + by.len();
            count += 1;
        }
        if count > 0 {
            self.history.join_since(before);
            self.history.end_group();
        }
        count
    }

    pub fn matching_bracket(&self, at: usize) -> Option<usize> {
        const PAIRS: [[u8; 2]; 3] = [*b"()", *b"[]", *b"{}"];
        let bracket = *self.text.get(at)?;
        let [open, close] = PAIRS.into_iter().find(|pair| pair.contains(&bracket))?;
        let mut depth = 0;
        let mut is_match = |&place: &usize| {
            let byte = self.text[place];
            depth += i32::from(byte == open) - i32::from(byte == close);
            depth == 0 && (byte == open || byte == close)
        };
        if bracket == open {
            (at..self.text.len()).find(is_match)
        } else {
            (0..=at).rev().find(|place| is_match(place))
        }
    }
}
