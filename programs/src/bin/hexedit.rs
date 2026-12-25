#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::*;
use ulib::console::write;
use ulib::keys::{BACK, DELETE, DOWN, ENTER, ESCAPE, LEFT, RIGHT, UP, wait_for_key};
use ulib::{clear, files, print, program, set_color};

const MOST_BYTES: usize = 32_768;
const LONGEST_PATTERN: usize = 16;
const COLUMNS: usize = 8;
const ROWS: usize = 12;

#[derive(Default)]
struct Pattern {
    bytes: Vec<u8>,
    high_digit: Option<u8>,
}

enum Mode {
    Editing,
    GoingTo(u64),
    Searching(Pattern),
}

struct Editor {
    name: Vec<u8>,
    bytes: Vec<u8>,
    saved: Vec<u8>,
    at: usize,
    top: usize,
    is_low_digit: bool,
    pattern: Vec<u8>,
    is_not_found: bool,
}

fn hex_digit(key: u8) -> Option<u8> {
    char::from(key).to_digit(16).map(|digit| digit as u8)
}

impl Editor {
    fn is_read_only(&self) -> bool {
        self.bytes.len() == MOST_BYTES
    }

    fn move_to(&mut self, at: usize) {
        self.at = at.min(self.bytes.len() - 1);
        self.is_low_digit = false;
    }

    fn find_next(&mut self) {
        let starts = (self.at + 1..self.bytes.len()).chain(0..=self.at);
        let found = starts.into_iter().find(|&at| self.bytes[at..].starts_with(&self.pattern));
        match found.filter(|_| !self.pattern.is_empty()) {
            Some(at) => self.move_to(at),
            None => self.is_not_found = true,
        }
    }

    fn put_digit(&mut self, digit: u8) {
        let byte = &mut self.bytes[self.at];
        if self.is_low_digit {
            *byte = *byte & 0xF0 | digit;
            self.move_to(self.at + 1);
        } else {
            *byte = digit << 4 | *byte & 0x0F;
            self.is_low_digit = true;
        }
    }

    fn press(&mut self, key: u8) -> Option<Mode> {
        const PAGE: usize = ROWS * COLUMNS;
        self.is_not_found = false;
        match key {
            b'/' => return Some(Mode::Searching(Pattern::default())),
            b'g' => return Some(Mode::GoingTo(0)),
            b'N' => self.find_next(),
            b's' if !self.is_read_only() => {
                if files::write(&self.name, &self.bytes) {
                    self.saved.clone_from(&self.bytes);
                }
            }
            LEFT => self.move_to(self.at.saturating_sub(1)),
            RIGHT => self.move_to(self.at + 1),
            UP => self.move_to(self.at.checked_sub(COLUMNS).unwrap_or(self.at)),
            DOWN if self.at + COLUMNS < self.bytes.len() => self.move_to(self.at + COLUMNS),
            DOWN => self.is_low_digit = false,
            b'n' => self.move_to(self.at + PAGE),
            b'p' => self.move_to(self.at.saturating_sub(PAGE)),
            _ => self.put_digit(hex_digit(key).filter(|_| !self.is_read_only())?),
        }
        Some(Mode::Editing)
    }

    fn press_in_offset(&mut self, offset: u64, key: u8) -> Mode {
        match key {
            ESCAPE => Mode::Editing,
            ENTER | b'\r' => {
                self.move_to(offset.try_into().unwrap_or(usize::MAX));
                Mode::Editing
            }
            BACK | DELETE => Mode::GoingTo(offset / 16),
            _ => Mode::GoingTo(hex_digit(key).map_or(offset, |digit| offset << 4 | u64::from(digit))),
        }
    }

    fn press_in_pattern(&mut self, mut pattern: Pattern, key: u8) -> Mode {
        match key {
            ESCAPE => return Mode::Editing,
            ENTER | b'\r' => {
                self.pattern = pattern.bytes;
                if !self.pattern.is_empty() {
                    self.find_next();
                }
                return Mode::Editing;
            }
            BACK | DELETE => {
                if pattern.high_digit.take().is_none() {
                    pattern.bytes.pop();
                }
            }
            _ => {
                if let Some(digit) = hex_digit(key).filter(|_| pattern.bytes.len() < LONGEST_PATTERN) {
                    match pattern.high_digit.take() {
                        Some(high) => pattern.bytes.push(high << 4 | digit),
                        None => pattern.high_digit = Some(digit),
                    }
                }
            }
        }
        Mode::Searching(pattern)
    }

    fn show_row(&self, start: usize) {
        let row = start..self.bytes.len().min(start + COLUMNS);
        print!(in Grey, "{start:04x}  ");
        for at in row.clone() {
            set_color(match at {
                _ if at == self.at => Cyan,
                _ if self.bytes[at] != self.saved[at] => Orange,
                _ => Green,
            });
            print!("{:02x}", self.bytes[at]);
            print!(in Green, " ");
        }
        print!("{:1$} ", "", (COLUMNS - row.len()) * 3);
        for at in row {
            set_color(if at == self.at { Cyan } else { Blue });
            let byte = self.bytes[at];
            write(&[if matches!(byte, b' '..=b'~') { byte } else { b'.' }]);
        }
        print!(in Green, "\n");
    }

    fn show(&mut self, mode: &Mode) {
        let row = self.at / COLUMNS;
        self.top = self.top.min(row).max((row + 1).saturating_sub(ROWS));
        clear();
        print!(in Cyan, " hexedit ");
        print!(in Grey, "");
        write(&self.name);
        if self.bytes != self.saved {
            print!(" *");
        }
        if self.is_read_only() {
            print!(in Red, " [RO]");
        }
        print!(in Grey, "  @{:04x}{}", self.at, if self.is_low_digit { " lo" } else { "" });
        if self.is_not_found {
            print!(in Red, " !notfound");
        }
        print!(in Green, "\n");
        print!(in Grey, "      00 01 02 03 04 05 06 07\n");
        for row in self.top..self.bytes.len().div_ceil(COLUMNS).min(self.top + ROWS) {
            self.show_row(row * COLUMNS);
        }
        set_color(Grey);
        match mode {
            Mode::Editing => print!("\n arrows/np/g  /N find  0-9a-f edit s save"),
            Mode::GoingTo(offset) => print!("\n goto: {:04x}  (enter jump, esc cancel)", offset & 0xFFFF),
            Mode::Searching(pattern) => {
                print!("\n find: ");
                pattern.bytes.iter().for_each(|byte| print!("{byte:02x} "));
                print!(" (enter, esc)");
            }
        }
        set_color(Green);
    }
}

fn run() -> i32 {
    let mut room = [0; 63];
    let name: &[u8] = match &*program::argument(&mut room) {
        [] => b"README.TXT",
        name => name,
    };
    let bytes = match files::read_start(name, MOST_BYTES) {
        Some(bytes) if !bytes.is_empty() => bytes,
        bytes => {
            print!("hexedit: {}", if bytes.is_none() { "cannot read " } else { "" });
            write(name);
            print!("{}\n", if bytes.is_none() { "" } else { " is empty" });
            return 1;
        }
    };
    let mut editor = Editor {
        name: name.into(),
        saved: bytes.clone(),
        bytes,
        at: 0,
        top: 0,
        is_low_digit: false,
        pattern: Vec::new(),
        is_not_found: false,
    };
    let mut mode = Mode::Editing;
    editor.show(&mode);
    loop {
        let key = wait_for_key();
        mode = match mode {
            Mode::Editing if matches!(key, b'q' | ESCAPE) => return 0,
            Mode::Editing => match editor.press(key) {
                Some(mode) => mode,
                None => {
                    mode = Mode::Editing;
                    continue;
                }
            },
            Mode::GoingTo(offset) => editor.press_in_offset(offset, key),
            Mode::Searching(pattern) => editor.press_in_pattern(pattern, key),
        };
        editor.show(&mode);
    }
}

ulib::main!(run);
