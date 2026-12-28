mod copies;

use alloc::vec::Vec;
use core::arch::global_asm;

pub use copies::{Copy, Input, NotMapped, Output, fill_in_parts, free_all, input, output, take_in_parts};

use crate::cpu::Registers;
use crate::mappings::handle_fault;
use crate::memory::PAGE;
use crate::memory::tables::{COPY_ON_WRITE, UserPage, WRITABLE, user_page};

// Another thread of the program can take a page away between the look at it and the copy.
global_asm!(
    ".globl copy_program_bytes",
    "copy_program_bytes:",
    "mov rcx, rdx",
    ".globl program_byte_copy",
    "program_byte_copy:",
    "rep movsb",
    "mov eax, 1",
    "ret",
    ".globl program_copy_failed",
    "program_copy_failed:",
    "xor eax, eax",
    "ret",
    ".globl exchange_program_word",
    "exchange_program_word:",
    "mov eax, esi",
    ".globl program_word_exchange",
    "program_word_exchange:",
    "lock cmpxchg [rdi], edx",
    "mov [rcx], eax",
    "mov eax, 1",
    "ret",
);

unsafe extern "sysv64" {
    fn copy_program_bytes(to: *mut u8, from: *const u8, len: usize) -> bool;
    fn exchange_program_word(place: *mut u32, expected: u32, new: u32, seen: *mut u32) -> bool;
    fn program_byte_copy();
    fn program_word_exchange();
    fn program_copy_failed();
}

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

pub fn end_copy(registers: &mut Registers) -> bool {
    let can_fail = [program_byte_copy as *const (), program_word_exchange as *const ()];
    let is_copy = can_fail.iter().any(|&place| registers.rip == place as u64);
    if is_copy {
        registers.rip = program_copy_failed as *const () as u64;
    }
    is_copy
}

/// The page may have been swapped out or shared since the look at it, which the next look repairs.
fn try_when_ready(is_ready: impl Fn() -> bool, mut access: impl FnMut() -> bool) -> bool {
    const MOST_TRIES: usize = 1000;
    for _ in 0..MOST_TRIES {
        if !is_ready() {
            return false;
        }
        if access() {
            return true;
        }
    }
    false
}

fn copy(is_ready: impl Fn() -> bool, to: *mut u8, from: *const u8, len: usize) -> bool {
    // SAFETY: the callers pass one end in the kernel, and the other end is memory of the program, where a copy may fail.
    try_when_ready(is_ready, || unsafe { copy_program_bytes(to, from, len) })
}

/// Copies, so that the program cannot change the bytes between their check and their use.
pub fn read(address: u64, out: &mut [u8]) -> bool {
    let from = core::ptr::with_exposed_provenance(address as usize);
    copy(|| is_range_ready(address, out.len() as u64), out.as_ptr().cast_mut(), from, out.len())
}

pub fn write(address: u64, bytes: &[u8]) -> bool {
    let to = core::ptr::with_exposed_provenance_mut(address as usize);
    copy(|| prepare_write(address, bytes.len() as u64), to, bytes.as_ptr(), bytes.len())
}

pub fn update(address: u64, change: impl Fn(u32) -> u32) -> Option<u32> {
    let place = core::ptr::with_exposed_provenance_mut(address as usize);
    let mut word = [0; 4];
    read(address, &mut word).then_some(())?;
    let mut expected = u32::from_ne_bytes(word);
    loop {
        let (new, mut seen) = (change(expected), expected);
        // SAFETY: the place is memory of the program, where the exchange may fail, and `seen` is a word of this function.
        let exchange = || unsafe { exchange_program_word(place, expected, new, &raw mut seen) };
        try_when_ready(|| prepare_write(address, 4), exchange).then_some(())?;
        if seen == expected {
            return Some(seen);
        }
        expected = seen;
    }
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

pub fn text(start: u64, most: usize) -> Option<Vec<u8>> {
    const PART: usize = 256;
    let mut text = Vec::new();
    let mut at = start;
    while text.len() < most {
        let mut part = [0; PART];
        let len = (PART - at as usize % PART).min(most - text.len());
        read(at, &mut part[..len]).then_some(())?;
        let end = part[..len].iter().position(|&byte| byte == 0);
        text.try_reserve(PART).ok()?;
        text.extend_from_slice(&part[..end.unwrap_or(len)]);
        if end.is_some() {
            return Some(text);
        }
        at += len as u64;
    }
    None
}
