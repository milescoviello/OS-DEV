use core::sync::atomic::Ordering::Relaxed;

use super::settings::Key;
use super::{LOST, ROOM, Terminal, Typed};

const BACKSPACE: u8 = 8;
const DELETE: u8 = 127;
const RUB_OUT: &[u8] = b"\x08 \x08";

const fn is_control(byte: u8) -> bool {
    byte < b' ' && !matches!(byte, b'\n' | b'\t') || byte == DELETE
}

const fn goes_on(byte: u8) -> bool {
    byte & 0xC0 == 0x80
}

impl Terminal {
    pub fn print(&mut self, bytes: &[u8]) -> usize {
        if !self.settings.returns_at_line_end() {
            return self.output.put(bytes);
        }
        let mut done = 0;
        for line in bytes.split_inclusive(|&byte| byte == b'\n') {
            let text = line.strip_suffix(b"\n").unwrap_or(line);
            let taken = self.output.put(text);
            done += taken;
            if taken < text.len() {
                break;
            }
            if text.len() < line.len() {
                if self.output.room() < 2 {
                    break;
                }
                self.output.put(b"\r\n");
                done += 1;
            }
        }
        done
    }

    fn echo(&mut self, bytes: &[u8]) {
        if self.settings.shows_typed() {
            self.print(bytes);
            self.window_readers.wake();
        }
    }

    fn echo_key(&mut self, byte: u8) {
        const TO_LETTER: u8 = 0x40;
        if is_control(byte) && self.settings.shows_control_keys() {
            self.echo(&[b'^', byte ^ TO_LETTER]);
        } else {
            self.echo(&[byte]);
        }
    }

    fn rub_out(&mut self) {
        let line = &self.line[..self.line_len];
        let Some(&last) = line.last() else { return };
        let more =
            if self.settings.is_utf_8() { line.iter().rev().take_while(|&&byte| goes_on(byte)).count() } else { 0 };
        self.line_len = self.line_len.saturating_sub(more + 1);
        self.echo(RUB_OUT);
        if is_control(last) && self.settings.shows_control_keys() {
            self.echo(RUB_OUT);
        }
    }

    fn rub_out_word(&mut self) {
        for is_in_word in [false, true] {
            while self.line_len > 0 && (self.line[self.line_len - 1] != b' ') == is_in_word {
                self.rub_out();
            }
        }
    }

    pub fn finish_line(&mut self) {
        let len = core::mem::take(&mut self.line_len);
        let lost = len - self.input.put(&self.line[..len]);
        LOST.fetch_add(lost as u64, Relaxed);
        self.readers.wake();
    }

    pub fn forget_typed(&mut self) {
        self.line_len = 0;
        self.input.clear();
        self.window_writers.wake();
    }

    fn holds_output(&mut self, byte: u8) -> bool {
        if !self.settings.keys_hold_output() {
            return false;
        }
        let is_stop = self.settings.is_key(byte, Key::Stop);
        if !is_stop && !self.settings.is_key(byte, Key::Start) {
            return false;
        }
        self.holds_output = is_stop;
        self.window_readers.wake();
        true
    }

    fn add(&mut self, byte: u8) -> Typed {
        if self.line_len == ROOM {
            return if self.follows_linux { Typed::Taken } else { Typed::Refused };
        }
        self.echo_key(byte);
        self.line[self.line_len] = byte;
        self.line_len += 1;
        Typed::Taken
    }

    fn end_line(&mut self, byte: u8) -> Typed {
        if self.line_len == ROOM {
            if !self.follows_linux {
                return Typed::Refused;
            }
            self.line_len -= 1;
        }
        self.add(byte);
        self.finish_line();
        Typed::Taken
    }

    fn type_raw(&mut self, byte: u8) -> Typed {
        let is_taken = self.input.put(&[byte]) == 1;
        self.readers.wake();
        if !is_taken {
            return Typed::Refused;
        }
        self.echo_key(byte);
        Typed::Taken
    }

    fn type_in_line(&mut self, byte: u8) -> Typed {
        let settings = self.settings;
        if core::mem::take(&mut self.takes_next) {
            return self.add(byte);
        }
        match byte {
            BACKSPACE | DELETE => self.rub_out(),
            _ if settings.is_key(byte, Key::Erase) => self.rub_out(),
            _ if settings.is_key(byte, Key::EraseLine) => (0..self.line_len).for_each(|_| self.rub_out()),
            _ if settings.is_extra_key(byte, Key::EraseWord) => self.rub_out_word(),
            _ if settings.is_extra_key(byte, Key::TakeNext) => {
                self.takes_next = true;
                if settings.shows_control_keys() {
                    self.echo(b"^\x08");
                }
            }
            _ if settings.is_key(byte, Key::EndOfFile) && self.line_len == 0 => {
                self.is_at_end = true;
                self.readers.wake();
            }
            _ if settings.is_key(byte, Key::EndOfFile) => self.finish_line(),
            b'\n' => return self.end_line(byte),
            _ if [Key::EndOfLine, Key::OtherEndOfLine].into_iter().any(|key| settings.is_key(byte, key)) => {
                return self.end_line(byte);
            }
            _ => return self.add(byte),
        }
        Typed::Taken
    }

    pub fn type_byte(&mut self, byte: u8) -> Typed {
        let Some(byte) = self.settings.typed(byte).filter(|&byte| self.takes_next || !self.holds_output(byte)) else {
            return Typed::Taken;
        };
        if let Some(signal) = self.settings.signal_of(byte).filter(|_| !self.takes_next) {
            if !self.settings.keeps_typed_at_signal() {
                self.line_len = 0;
                if self.follows_linux {
                    self.forget_typed();
                }
            }
            if self.settings.shows_control_keys() {
                self.echo_key(byte)
            } else {
                self.echo(b"^C\n")
            }
            return Typed::Signal(self.group, signal);
        }
        if self.settings.reads_lines() { self.type_in_line(byte) } else { self.type_raw(byte) }
    }
}
