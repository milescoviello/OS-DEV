use alloc::vec::Vec;

use crate::calls::call;
use abi::{SYS_list, SYS_readfile, SYS_savebmp, SYS_sha256, SYS_sha512, SYS_untar, SYS_unzip, SYS_writefile};

const LONGEST_SHORT_NAME: usize = 255;

pub(crate) fn with_name<T>(name: &[u8], use_name: impl FnOnce(u64) -> T) -> Option<T> {
    if name.contains(&0) {
        return None;
    }
    let (mut short, mut long) = ([0; LONGEST_SHORT_NAME + 1], Vec::new());
    let start = if let Some(room) = short[..LONGEST_SHORT_NAME].get_mut(..name.len()) {
        room.copy_from_slice(name);
        short.as_ptr()
    } else {
        long.try_reserve_exact(name.len() + 1).ok()?;
        long.extend_from_slice(name);
        long.push(0);
        long.as_ptr()
    };
    Some(use_name(start.addr() as u64))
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

pub enum Hash {
    Sha256,
    Sha512,
}

pub fn hash(name: impl AsRef<[u8]>, kind: Hash, room: &mut [u8; 160]) -> Option<&[u8]> {
    let call_number = match kind {
        Hash::Sha256 => SYS_sha256,
        Hash::Sha512 => SYS_sha512,
    };
    let write = |name| {
        // SAFETY: the kernel only reads the name, and writes at most `room.len()` bytes.
        unsafe { call(call_number, [name, room.as_mut_ptr().addr() as u64, room.len() as u64, 0, 0, 0]) }
    };
    with_name(name.as_ref(), write).filter(|&result| result >= 0)?;
    room.split(|&byte| byte == 0).next()
}

fn extract(call_number: u32, name: &[u8]) -> bool {
    // SAFETY: the kernel only reads the name.
    let extract = |name| unsafe { call(call_number, [name, 0, 0, 0, 0, 0]) };
    with_name(name, extract).is_some_and(|result| result >= 0)
}

pub fn extract_zip(name: impl AsRef<[u8]>) -> bool {
    extract(SYS_unzip, name.as_ref())
}

pub fn extract_tar(name: impl AsRef<[u8]>) -> bool {
    extract(SYS_untar, name.as_ref())
}
