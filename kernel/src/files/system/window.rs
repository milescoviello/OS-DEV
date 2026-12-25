use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::fmt;

/// Collects the part of a text that a program asked for. What prints often holds a lock, and the program's memory may
/// have to be read from a disk first.
pub struct Window {
    skip: u64,
    most: usize,
    kept: Vec<u8>,
}

impl Window {
    pub fn fill(offset: u64, out: &mut [u8], print: impl FnOnce(&mut Self) -> fmt::Result) -> usize {
        let mut window = Self { skip: offset, most: out.len(), kept: Vec::new() };
        _ = print(&mut window);
        let len = window.kept.len();
        out[..len].copy_from_slice(&window.kept);
        if let Some(end) = out.get_mut(len) {
            *end = 0;
        }
        len
    }

    pub fn add(&mut self, bytes: &[u8]) -> fmt::Result {
        let skipped = self.skip.min(bytes.len() as u64) as usize;
        self.skip -= skipped as u64;
        let rest = &bytes[skipped..];
        let part = &rest[..rest.len().min(self.most - self.kept.len())];
        self.kept.try_reserve(part.len()).map_err(|_| fmt::Error)?;
        self.kept.extend_from_slice(part);
        if part.len() == rest.len() { Ok(()) } else { Err(fmt::Error) }
    }

    pub fn add_from_c(&mut self, format: impl FnOnce(*mut c_char, c_int) -> c_int) -> fmt::Result {
        const ROOM: usize = 64 * 1024;
        let mut text: Vec<u8> = Vec::new();
        text.try_reserve_exact(ROOM).map_err(|_| fmt::Error)?;
        text.resize(ROOM, 0);
        let len = format(text.as_mut_ptr().cast(), ROOM as c_int);
        self.add(&text[..usize::try_from(len).unwrap_or(0).min(ROOM)])
    }
}

impl fmt::Write for Window {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.add(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_reads_any_part() {
        let mut out = [9; 6];
        let mut read = |offset, room: usize| {
            let len = Window::fill(offset, &mut out[..room], |out| {
                [&b"ab"[..], b"cde", b"f"].iter().try_for_each(|part| out.add(part))
            });
            out[..len].to_vec()
        };
        assert_eq!(read(0, 6), b"abcdef");
        assert_eq!(read(1, 3), b"bcd");
        assert_eq!(read(4, 6), b"ef");
        assert_eq!(read(6, 6), b"");
        assert_eq!(read(9, 0), b"");
    }
}
