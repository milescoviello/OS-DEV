use core::fmt::{self, Arguments, Write};

use crate::bindings::{SYS_caret, SYS_clear, SYS_read, SYS_setcolor, SYS_write};
use crate::calls::{ask, call};

const SCREEN: u64 = 1;
const KEYBOARD: u64 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Green,
    White,
    Red,
    Yellow,
    Cyan,
    Pink,
    Blue,
    Orange,
    Grey,
    Lime,
    Teal,
    Violet,
    Gold,
    Coral,
    Sky,
    Mint,
}

pub fn set_color(color: Color) {
    ask(SYS_setcolor, [color as u64]);
}

pub fn clear() {
    ask(SYS_clear, []);
}

pub fn show_caret(is_shown: bool) {
    ask(SYS_caret, [is_shown.into()]);
}

pub fn write(bytes: &[u8]) {
    // SAFETY: the kernel only reads the bytes.
    unsafe { call(SYS_write, [SCREEN, bytes.as_ptr().addr() as u64, bytes.len() as u64, 0, 0, 0]) };
}

struct Pieces {
    bytes: [u8; 256],
    len: usize,
}

impl Pieces {
    fn flush(&mut self) {
        write(&self.bytes[..self.len]);
        self.len = 0;
    }
}

impl Write for Pieces {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            if self.len == self.bytes.len() {
                self.flush();
            }
            self.bytes[self.len] = byte;
            self.len += 1;
        }
        Ok(())
    }
}

pub fn print(arguments: Arguments) {
    if let Some(text) = arguments.as_str() {
        return write(text.as_bytes());
    }
    let mut pieces = Pieces { bytes: [0; 256], len: 0 };
    let _ = pieces.write_fmt(arguments);
    pieces.flush();
}

pub fn print_cells(cells: impl IntoIterator<Item = (u8, Color)>) {
    let mut run = [0; 80];
    let mut len = 0;
    let mut color = Color::Green;
    for (character, next) in cells {
        if len == run.len() || next != color && len > 0 {
            set_color(color);
            write(&run[..len]);
            len = 0;
        }
        color = next;
        run[len] = character;
        len += 1;
    }
    set_color(color);
    write(&run[..len]);
}

pub fn print_in(color: Color, arguments: Arguments) {
    set_color(color);
    print(arguments);
}

#[macro_export]
macro_rules! print {
    (in $color:ident, $($message:tt)*) => { $crate::console::print_in($crate::Color::$color, format_args!($($message)*)) };
    ($($message:tt)*) => { $crate::console::print(format_args!($($message)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    (in $color:ident, $($message:tt)*) => { $crate::print!(in $color, "{}\n", format_args!($($message)*)) };
    ($($message:tt)*) => { $crate::print!("{}\n", format_args!($($message)*)) };
}

pub fn read_line(room: &mut [u8]) -> &[u8] {
    // SAFETY: the kernel writes at most `room.len()` bytes there.
    let len = unsafe { call(SYS_read, [KEYBOARD, room.as_mut_ptr().addr() as u64, room.len() as u64, 0, 0, 0]) };
    let line = &room[..usize::try_from(len).unwrap_or(0)];
    line.strip_suffix(b"\n").unwrap_or(line)
}
