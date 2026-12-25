use core::ffi::{c_char, c_int};
use core::fmt::{self, Write};

pub struct Text<'a> {
    room: &'a mut [u8],
    len: usize,
}

impl<'a> Text<'a> {
    pub fn new(room: &'a mut [u8]) -> Self {
        Self { room, len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn has_room_for(&self, len: usize) -> bool {
        self.room.len() - self.len > len
    }
}

impl Write for Text<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = &mut self.room[self.len..];
        let len = text.len().min(room.len());
        room[..len].copy_from_slice(&text.as_bytes()[..len]);
        self.len += len;
        if len == text.len() { Ok(()) } else { Err(fmt::Error) }
    }
}

/// # Safety
/// `out` has room for `size` bytes.
pub unsafe fn print_to(out: *mut c_char, size: c_int, print: impl FnOnce(&mut Text) -> fmt::Result) -> c_int {
    let Some(room) = usize::try_from(size).ok().and_then(|size| size.checked_sub(1)) else { return 0 };
    // SAFETY: passed on to the caller.
    let mut text = Text::new(unsafe { capi::memory::zeroed(out.cast(), room) });
    let _ = print(&mut text);
    let len = text.len;
    // SAFETY: `len` is at most one less than `size`.
    unsafe { out.add(len).write(0) };
    len as c_int
}

pub struct Hex<'a>(pub &'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(out, "{byte:02x}"))
    }
}
