use core::ffi::{c_char, c_int};

use capi::export;
use capi::memory::{Buffer, bytes};

use crate::lock::Lock;

pub const MOST: usize = 2047;

struct Clipboard {
    text: [u8; MOST],
    len: usize,
}

static CLIPBOARD: Lock<Clipboard> = Lock::new(Clipboard { text: [0; MOST], len: 0 });

pub fn write(text: &[u8]) {
    let mut clipboard = CLIPBOARD.lock();
    let len = text.len().min(MOST);
    clipboard.text[..len].copy_from_slice(&text[..len]);
    clipboard.len = len;
}

pub fn read(out: &mut [u8]) -> usize {
    let clipboard = CLIPBOARD.lock();
    let len = clipboard.len.min(out.len());
    out[..len].copy_from_slice(&clipboard.text[..len]);
    len
}

export! {
    unsafe fn clip_set(text: *const c_char, len: c_int) {
        let text = bytes(text, len);
        let mut copy = [0; MOST];
        let len = text.len().min(MOST);
        copy[..len].copy_from_slice(&text[..len]);
        write(&copy[..len]);
    }
    unsafe fn clip_get(out: *mut c_char, size: c_int) -> c_int {
        let mut copy = [0; MOST];
        let len = read(&mut copy);
        let out = Buffer::new(out, size);
        let len = len.min(out.room());
        out.set(&copy[..len]);
        len as c_int
    }
}
