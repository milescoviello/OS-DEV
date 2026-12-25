use core::fmt::{self, Write};

use crate::bindings::console_write_n;

const LINE: usize = 256;

pub fn write(text: &[u8]) {
    // SAFETY: the pointer and length describe `text`, and the console only reads it.
    unsafe { console_write_n(text.as_ptr().cast(), text.len() as u64) };
}

/// Printed in one piece, because the console lock is released between two writes and other CPUs print too.
pub struct Line {
    text: [u8; LINE],
    len: usize,
}

impl Line {
    pub fn print(arguments: fmt::Arguments) {
        let mut line = Self { text: [0; LINE], len: 0 };
        let _ = line.write_fmt(arguments);
        let end = line.len.min(LINE - 1);
        line.text[end] = b'\n';
        write(&line.text[..=end]);
    }
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = &mut self.text[self.len..];
        let len = room.len().min(text.len());
        room[..len].copy_from_slice(&text.as_bytes()[..len]);
        self.len += len;
        Ok(())
    }
}

#[macro_export]
macro_rules! log {
    ($($arguments:tt)*) => {
        $crate::console::Line::print(format_args!($($arguments)*))
    };
}
