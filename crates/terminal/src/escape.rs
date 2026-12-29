use core::fmt::{self, Write};

use crate::colors::{bright, brighter, nearest, of_256, plain};
use crate::{MOST_KEPT, MOST_LINES, Pen, Terminal, USUAL_PEN};

const ESCAPE: u8 = 0x1B;
const BELL: u8 = 0x07;
const LONGEST: usize = 64;
const MOST_NUMBERS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Text,
    Escape,
    Sequence,
    Title,
    TitleEscape,
    Hidden,
    HiddenEscape,
    SkipOne,
}

pub struct Parser {
    state: State,
    sequence: [u8; LONGEST],
    len: usize,
    private: Option<u8>,
    code_point: u32,
    missing: u8,
}

struct Numbers {
    values: [i32; MOST_NUMBERS],
    len: usize,
}

#[derive(Clone, Copy)]
pub struct Answer {
    bytes: [u8; 32],
    len: usize,
}

impl Answer {
    pub const EMPTY: Self = Self { bytes: [0; 32], len: 0 };

    pub fn get(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl Write for Answer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.bytes.get_mut(self.len..self.len + text.len()).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.len += text.len();
        Ok(())
    }
}

impl Parser {
    pub const fn new() -> Self {
        Self { state: State::Text, sequence: [0; LONGEST], len: 0, private: None, code_point: 0, missing: 0 }
    }

    fn numbers(&self) -> Numbers {
        let mut numbers = Numbers { values: [0; MOST_NUMBERS], len: 1 };
        for &byte in &self.sequence[..self.len] {
            let value = &mut numbers.values[numbers.len - 1];
            match byte {
                b'0'..=b'9' => *value = value.saturating_mul(10).saturating_add(i32::from(byte - b'0')),
                b';' if numbers.len < MOST_NUMBERS => numbers.len += 1,
                b';' => *value = 0,
                _ => {}
            }
        }
        numbers
    }

    fn code_point(&mut self, byte: u8) -> Option<u32> {
        self.code_point = self.code_point << 6 | u32::from(byte & 0x3F);
        self.missing -= 1;
        (self.missing == 0).then_some(self.code_point)
    }
}

impl Numbers {
    fn get(&self, index: usize) -> i32 {
        self.values.get(index).copied().filter(|_| index < self.len).unwrap_or(0)
    }

    fn count(&self, index: usize) -> usize {
        self.get(index).max(1) as usize
    }

    fn as_slice(&self) -> &[i32] {
        &self.values[..self.len]
    }
}

impl Pen {
    fn change(&mut self, numbers: &[i32]) {
        let mut rest = numbers;
        while let [number, after @ ..] = rest {
            rest = after;
            match (*number, after) {
                (0, _) => *self = USUAL_PEN,
                (1, _) => (self.is_bold, self.color) = (true, brighter(self.color)),
                (22, _) => self.is_bold = false,
                (7, _) => self.is_inverted = true,
                (27, _) => self.is_inverted = false,
                (39, _) => self.color = 0,
                (49, _) => self.background = None,
                (number @ 30..=37, _) => {
                    let number = number as u8 - 30;
                    self.color = if self.is_bold { bright(number) } else { plain(number) };
                }
                (number @ 90..=97, _) => self.color = bright(number as u8 - 90),
                (number @ 40..=47, _) => self.background = Some(plain(number as u8 - 40)),
                (number @ 100..=107, _) => self.background = Some(bright(number as u8 - 100)),
                (kind @ (38 | 48), &[5, color, ref after @ ..]) => {
                    self.set(kind, of_256(color));
                    rest = after;
                }
                (kind @ (38 | 48), &[2, red, green, blue, ref after @ ..]) => {
                    self.set(kind, nearest(red, green, blue));
                    rest = after;
                }
                _ => {}
            }
        }
    }

    fn set(&mut self, kind: i32, color: u8) {
        if kind == 38 {
            self.color = color;
        } else {
            self.background = Some(color);
        }
    }
}

impl Terminal {
    pub fn write(&mut self, bytes: &[u8], reply: &mut impl FnMut(&[u8])) -> Option<()> {
        self.prepare()?;
        bytes.iter().for_each(|&byte| self.take(byte, reply));
        Some(())
    }

    fn take(&mut self, byte: u8, reply: &mut impl FnMut(&[u8])) {
        let parser = &mut self.parser;
        match parser.state {
            State::Text => self.take_text(byte),
            State::Escape => self.take_escape(byte),
            State::Sequence => match byte {
                b'?' | b'>' | b'<' | b'=' if parser.len == 0 => parser.private = Some(byte),
                0x40..=0x7E => {
                    parser.state = State::Text;
                    self.run(byte, reply);
                }
                _ if parser.len < LONGEST => {
                    parser.sequence[parser.len] = byte;
                    parser.len += 1;
                }
                _ => {}
            },
            State::Title | State::Hidden => match byte {
                BELL => parser.state = State::Text,
                ESCAPE if parser.state == State::Title => parser.state = State::TitleEscape,
                ESCAPE => parser.state = State::HiddenEscape,
                _ => {}
            },
            State::TitleEscape | State::HiddenEscape if byte == b'\\' => parser.state = State::Text,
            State::TitleEscape => parser.state = State::Title,
            State::HiddenEscape => parser.state = State::Hidden,
            State::SkipOne => parser.state = State::Text,
        }
    }

    fn take_text(&mut self, byte: u8) {
        let parser = &mut self.parser;
        if parser.missing > 0 && byte & 0xC0 == 0x80 {
            if let Some(glyph) = parser.code_point(byte).and_then(font::byte).filter(|&glyph| glyph != 0) {
                self.put(glyph);
            }
            return;
        }
        parser.missing = 0;
        match byte {
            ESCAPE => parser.state = State::Escape,
            ..0x80 => self.put(byte),
            0xC0..=0xDF => (parser.code_point, parser.missing) = (u32::from(byte & 0x1F), 1),
            0xE0..=0xEF => (parser.code_point, parser.missing) = (u32::from(byte & 0x0F), 2),
            0xF0..=0xF7 => (parser.code_point, parser.missing) = (u32::from(byte & 0x07), 3),
            _ => {}
        }
    }

    fn take_escape(&mut self, byte: u8) {
        self.parser.state = match byte {
            b'[' => State::Sequence,
            b']' => State::Title,
            b'P' | b'_' | b'^' | b'X' => State::Hidden,
            b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'#' | b'%' => State::SkipOne,
            _ => State::Text,
        };
        (self.parser.len, self.parser.private) = (0, None);
        match byte {
            b'7' => self.saved = Some(self.at),
            b'8' => self.go_to_saved(),
            b'D' => self.go_down(),
            b'E' => self.new_line(),
            b'M' => {
                self.go_up();
                self.wraps_next = false;
            }
            b'c' => self.reset(),
            _ => {}
        }
    }

    fn go_to_saved(&mut self) {
        if let Some(saved) = self.saved {
            self.at = saved;
            self.stay_inside();
            self.wraps_next = false;
        }
    }

    fn set_mode(&mut self, mode: i32, is_on: bool) {
        match mode {
            7 => self.never_wraps = !is_on,
            25 => self.hides_caret = !is_on,
            1047 | 1049 if is_on => self.cover(),
            1047 | 1049 => self.uncover(),
            1000 | 1002 | 1003 => self.mouse.change(mode, is_on),
            1006 => self.mouse.is_extended = is_on,
            2004 => self.marks_pastes = is_on,
            _ => {}
        }
    }

    fn go_to(&mut self, x: usize, y: usize) {
        (self.at.x, self.at.y) = (x, y);
        self.stay_inside();
        self.wraps_next = false;
    }

    fn run(&mut self, last: u8, reply: &mut impl FnMut(&[u8])) {
        let numbers = self.parser.numbers();
        if let Some(private) = self.parser.private {
            if private == b'?' && matches!(last, b'h' | b'l') {
                numbers.as_slice().iter().for_each(|&mode| self.set_mode(mode, last == b'h'));
            }
            return;
        }
        let (first, count) = (numbers.get(0), numbers.count(0));
        let (x, y) = (self.at.x, self.at.y);
        match last {
            b'm' => self.at.pen.change(numbers.as_slice()),
            b'G' => self.go_to(count - 1, y),
            b'd' => self.at.y = (count - 1).min(self.lines - 1),
            b'A' => self.go_to(x, y.saturating_sub(count)),
            b'B' => self.go_to(x, y + count),
            b'C' => self.go_to(x + count, y),
            b'D' => self.go_to(x.saturating_sub(count), y),
            b'E' => self.go_to(0, y + count),
            b'F' => self.go_to(0, y.saturating_sub(count)),
            b'H' | b'f' => self.go_to(numbers.count(1) - 1, count - 1),
            b'J' => self.erase_screen(first),
            b'K' => {
                let start = if matches!(first, 1 | 2) { 0 } else { x };
                self.erase(y, start..if first == 1 { x + 1 } else { self.columns });
                self.wraps_next = false;
            }
            b'L' => self.insert_lines(count),
            b'M' => self.delete_lines(count),
            b'P' => self.delete_glyphs(count),
            b'@' => self.insert_glyphs(count),
            b'X' => self.erase(y, x..x + count),
            b'S' => {
                (0..count.min(MOST_LINES + MOST_KEPT)).for_each(|_| self.scroll_up());
                self.at.y = self.bottom();
            }
            b'T' => (0..count.min(MOST_LINES)).for_each(|_| self.scroll_down()),
            b'r' => {
                let bottom = if numbers.get(1) > 0 { numbers.count(1).min(self.lines) } else { self.lines } - 1;
                let top = count - 1;
                self.region = (top < bottom).then_some((top, bottom));
                self.go_to(0, self.top());
            }
            b's' => self.saved = Some(self.at),
            b'u' => self.go_to_saved(),
            b'n' if first == 6 => {
                let mut answer = Answer::EMPTY;
                let _ = write!(answer, "\x1b[{};{}R", y + 1, x + 1);
                reply(answer.get());
            }
            b'n' if first == 5 => reply(b"\x1b[0n"),
            b'c' => reply(b"\x1b[?6c"),
            _ => {}
        }
    }

    fn erase_screen(&mut self, part: i32) {
        let (x, y, columns) = (self.at.x, self.at.y, self.columns);
        match part {
            1 => {
                (0..y).for_each(|y| self.erase(y, 0..columns));
                self.erase(y, 0..x + 1);
            }
            2 | 3 => (0..self.lines).for_each(|y| self.erase(y, 0..columns)),
            _ => {
                self.erase(y, x..columns);
                (y + 1..self.lines).for_each(|y| self.erase(y, 0..columns));
            }
        }
        if part == 3 {
            self.forget_kept();
        }
        self.wraps_next = false;
    }
}
