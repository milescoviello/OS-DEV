use alloc::vec::Vec;

use crate::mappings::handle_fault;
use crate::memory::PAGE;
use crate::memory::tables::{COPY_ON_WRITE, UserPage, WRITABLE, user_page};

const WRITE_TO_MISSING_PAGE: u64 = 0x6;
const WRITE_TO_PRESENT_PAGE: u64 = 0x7;

fn is_ready(page: u64) -> bool {
    match user_page(page) {
        UserPage::Missing => handle_fault(page, 0) && matches!(user_page(page), UserPage::Mapped(_)),
        UserPage::Forbidden => false,
        UserPage::Mapped(_) => true,
    }
}

/// A page from a file first appears as a shared one, and is then copied.
fn is_ready_for_writes(page: u64) -> bool {
    const MOST_LOOKS: usize = 4;
    for _ in 0..MOST_LOOKS {
        let access = match user_page(page) {
            UserPage::Forbidden => return false,
            UserPage::Mapped(entry) if entry & (COPY_ON_WRITE | WRITABLE) == WRITABLE => return true,
            UserPage::Mapped(_) => WRITE_TO_PRESENT_PAGE,
            UserPage::Missing => WRITE_TO_MISSING_PAGE,
        };
        if !handle_fault(page, access) {
            return false;
        }
    }
    false
}

fn has_all_pages(start: u64, len: u64, is_right: impl FnMut(u64) -> bool) -> bool {
    let Some(end) = start.checked_add(len) else { return false };
    len == 0 || (start & !(PAGE - 1)..end).step_by(PAGE as usize).all(is_right)
}

pub fn is_range_ready(start: u64, len: u64) -> bool {
    has_all_pages(start, len, is_ready)
}

pub fn prepare_write(start: u64, len: u64) -> bool {
    has_all_pages(start, len, is_ready_for_writes)
}

/// Copies, so that the program cannot change the bytes between their check and their use.
pub fn read(address: u64, out: &mut [u8]) -> bool {
    let is_readable = is_range_ready(address, out.len() as u64);
    if is_readable {
        let from = core::ptr::with_exposed_provenance::<u8>(address as usize);
        // SAFETY: the program may read this range, so it is mapped, and `out` is kernel memory.
        unsafe { from.copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
    }
    is_readable
}

pub fn write(address: u64, bytes: &[u8]) -> bool {
    let is_writable = prepare_write(address, bytes.len() as u64);
    if is_writable {
        let to = core::ptr::with_exposed_provenance_mut::<u8>(address as usize);
        // SAFETY: the program may write to this range, so it is mapped, and `bytes` is kernel memory.
        unsafe { to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    }
    is_writable
}

pub fn write_words(address: u64, words: &[u64]) -> bool {
    let mut at = address;
    words.iter().all(|word| {
        let is_written = write(at, &word.to_le_bytes());
        at = at.wrapping_add(8);
        is_written
    })
}

pub fn read_words(address: u64, out: &mut [u64]) -> bool {
    let mut at = address;
    out.iter_mut().all(|word| {
        let mut bytes = [0; 8];
        let is_read = read(at, &mut bytes);
        *word = u64::from_le_bytes(bytes);
        at = at.wrapping_add(8);
        is_read
    })
}

/// Another thread of the program can still change these bytes, so whoever checks one uses its own copy of it.
pub fn slice<'a>(start: u64, len: usize) -> Option<&'a [u8]> {
    is_range_ready(start, len as u64).then_some(())?;
    let start = if len == 0 { core::ptr::dangling() } else { core::ptr::with_exposed_provenance(start as usize) };
    // SAFETY: the program may use this range, so it is mapped.
    Some(unsafe { core::slice::from_raw_parts(start, len) })
}

pub fn slice_mut<'a>(start: u64, len: usize) -> Option<&'a mut [u8]> {
    prepare_write(start, len as u64).then_some(())?;
    let start =
        if len == 0 { core::ptr::dangling_mut() } else { core::ptr::with_exposed_provenance_mut(start as usize) };
    // SAFETY: as in `slice`.
    Some(unsafe { core::slice::from_raw_parts_mut(start, len) })
}

/// The text up to its zero, or nothing if that does not come within `most` bytes.
pub fn text(start: u64, most: usize) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    let mut at = start;
    while text.len() < most {
        let len = ((PAGE - at % PAGE) as usize).min(most - text.len());
        let part = slice(at, len)?;
        let end = part.iter().position(|&byte| byte == 0);
        let part = &part[..end.unwrap_or(len)];
        text.try_reserve(part.len()).ok()?;
        text.extend_from_slice(part);
        if end.is_some() {
            return Some(text);
        }
        at += len as u64;
    }
    None
}
