use alloc::vec::Vec;

use crate::bindings::{SYS_list, SYS_readfile, SYS_savebmp, SYS_writefile};
use crate::calls::call;

const LONGEST_NAME: usize = 255;

pub(crate) fn with_name<T>(name: &[u8], use_name: impl FnOnce(u64) -> T) -> Option<T> {
    let mut ended = [0; LONGEST_NAME + 1];
    ended.get_mut(..name.len()).filter(|_| name.len() <= LONGEST_NAME && !name.contains(&0))?.copy_from_slice(name);
    Some(use_name(ended.as_ptr().addr() as u64))
}

fn read_into(name: u64, start: *mut u8, room: usize) -> Option<usize> {
    // SAFETY: the callers own `room` bytes at `start`, and the name ends in a zero byte.
    usize::try_from(unsafe { call(SYS_readfile, [name, start.addr() as u64, room as u64, 0, 0, 0]) }).ok()
}

pub fn read(name: impl AsRef<[u8]>, out: &mut [u8]) -> Option<&mut [u8]> {
    let len = with_name(name.as_ref(), |name| read_into(name, out.as_mut_ptr(), out.len()))??;
    out.get_mut(..len)
}

pub fn read_start(name: impl AsRef<[u8]>, most: usize) -> Option<Vec<u8>> {
    let mut bytes: Vec<u8> = Vec::new();
    bytes.try_reserve_exact(most).ok()?;
    let len = with_name(name.as_ref(), |name| read_into(name, bytes.as_mut_ptr(), most))??;
    // SAFETY: the kernel wrote that many bytes.
    unsafe { bytes.set_len(len.min(most)) };
    Some(bytes)
}

pub fn write(name: impl AsRef<[u8]>, bytes: &[u8]) -> bool {
    let write = |name| {
        // SAFETY: the kernel only reads the name and the bytes.
        unsafe { call(SYS_writefile, [name, bytes.as_ptr().addr() as u64, bytes.len() as u64, 0, 0, 0]) }
    };
    with_name(name.as_ref(), write).is_some_and(|written| written >= 0)
}

pub fn save_picture(name: impl AsRef<[u8]>, pixels: &[u32], width: usize) -> bool {
    let height = pixels.len() / width.max(1);
    let save = |name| {
        // SAFETY: the kernel only reads the name and the pixels.
        unsafe { call(SYS_savebmp, [name, pixels.as_ptr().addr() as u64, width as u64, height as u64, 0, 0]) }
    };
    with_name(name.as_ref(), save).is_some_and(|result| result >= 0)
}

pub fn list(most: usize) -> Vec<u8> {
    let mut text: Vec<u8> = Vec::new();
    if text.try_reserve_exact(most).is_err() {
        return text;
    }
    // SAFETY: the kernel writes at most `most` bytes there.
    let len = unsafe { call(SYS_list, [0, text.as_mut_ptr().addr() as u64, most as u64, 0, 0, 0]) };
    // SAFETY: the kernel wrote that many bytes.
    unsafe { text.set_len(usize::try_from(len).unwrap_or(0).min(most)) };
    text
}
