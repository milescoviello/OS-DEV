use core::arch::naked_asm;
use core::ffi::{c_int, c_void};

/// From here on `rep` is faster. It takes tens of cycles to start, and the functions that come with the compiler use it
/// three times even for a few bytes.
const LONG: usize = 256;

/// # Safety
/// `from` can be read and `to` written for `len` bytes, and `to` is not inside of what is read.
#[cfg_attr(not(test), unsafe(export_name = "memcpy"))]
#[unsafe(naked)]
pub unsafe extern "C" fn copy(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void {
    naked_asm!(
        "mov rax, rdi",
        "cmp rdx, 16",
        "jb {short}",
        "mov r8, [rsi + rdx - 16]",
        "mov r9, [rsi + rdx - 8]",
        "lea r10, [rdi + rdx - 16]",
        "cmp rdx, {LONG}",
        "ja 3f",
        "2:",
        "mov rcx, [rsi]",
        "mov r11, [rsi + 8]",
        "mov [rdi], rcx",
        "mov [rdi + 8], r11",
        "add rsi, 16",
        "add rdi, 16",
        "sub rdx, 16",
        "cmp rdx, 16",
        "ja 2b",
        "mov [r10], r8",
        "mov [r10 + 8], r9",
        "ret",
        "3:",
        "mov r11, [rsi]",
        "mov rcx, rdi",
        "neg rcx",
        "and rcx, 7",
        "add rsi, rcx",
        "add rdi, rcx",
        "sub rdx, rcx",
        "mov rcx, rdx",
        "shr rcx, 3",
        "rep movsq",
        "mov [rax], r11",
        "mov [r10], r8",
        "mov [r10 + 8], r9",
        "ret",
        short = sym copy_short,
        LONG = const LONG,
    )
}

/// Reads everything before it writes, so the two may overlap.
///
/// # Safety
/// As for `copy`, with fewer than 16 bytes, and `to` in `rax`.
#[unsafe(naked)]
unsafe extern "C" fn copy_short(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void {
    naked_asm!(
        "cmp edx, 8",
        "jb 2f",
        "mov rcx, [rsi]",
        "mov r8, [rsi + rdx - 8]",
        "mov [rdi], rcx",
        "mov [rdi + rdx - 8], r8",
        "ret",
        "2:",
        "cmp edx, 4",
        "jb 3f",
        "mov ecx, [rsi]",
        "mov r8d, [rsi + rdx - 4]",
        "mov [rdi], ecx",
        "mov [rdi + rdx - 4], r8d",
        "ret",
        "3:",
        "test edx, edx",
        "je 4f",
        "movzx ecx, byte ptr [rsi]",
        "movzx r8d, byte ptr [rsi + rdx - 1]",
        "mov r10d, edx",
        "shr r10d, 1",
        "movzx r9d, byte ptr [rsi + r10]",
        "mov [rdi], cl",
        "mov [rdi + r10], r9b",
        "mov [rdi + rdx - 1], r8b",
        "4:",
        "ret",
    )
}

/// # Safety
/// `from` can be read and `to` written for `len` bytes.
#[cfg_attr(not(test), unsafe(export_name = "memmove"))]
#[unsafe(naked)]
pub unsafe extern "C" fn copy_overlapping(to: *mut c_void, from: *const c_void, len: usize) -> *mut c_void {
    naked_asm!(
        "mov rax, rdi",
        "sub rax, rsi",
        "cmp rax, rdx",
        "jae {copy}",
        "mov rax, rdi",
        "cmp rdx, 16",
        "jb {short}",
        "mov r8, [rsi]",
        "mov r9, [rsi + 8]",
        "2:",
        "mov rcx, [rsi + rdx - 16]",
        "mov r11, [rsi + rdx - 8]",
        "mov [rdi + rdx - 16], rcx",
        "mov [rdi + rdx - 8], r11",
        "sub rdx, 16",
        "cmp rdx, 16",
        "ja 2b",
        "mov [rdi], r8",
        "mov [rdi + 8], r9",
        "ret",
        copy = sym copy,
        short = sym copy_short,
    )
}

/// # Safety
/// `to` can be written for `len` bytes.
#[cfg_attr(not(test), unsafe(export_name = "memset"))]
#[unsafe(naked)]
pub unsafe extern "C" fn fill(to: *mut c_void, byte: c_int, len: usize) -> *mut c_void {
    naked_asm!(
        "mov r8, rdi",
        "movzx ecx, sil",
        "movabs rax, 0x0101010101010101",
        "imul rax, rcx",
        "cmp rdx, 16",
        "jb 4f",
        "lea r10, [rdi + rdx - 16]",
        "cmp rdx, {LONG}",
        "ja 3f",
        "2:",
        "mov [rdi], rax",
        "mov [rdi + 8], rax",
        "add rdi, 16",
        "cmp rdi, r10",
        "jb 2b",
        "mov [r10], rax",
        "mov [r10 + 8], rax",
        "mov rax, r8",
        "ret",
        "3:",
        "mov [rdi], rax",
        "add rdi, 7",
        "and rdi, -8",
        "lea rcx, [r8 + rdx]",
        "sub rcx, rdi",
        "shr rcx, 3",
        "rep stosq",
        "mov [r10 + 8], rax",
        "mov rax, r8",
        "ret",
        "4:",
        "cmp edx, 8",
        "jb 5f",
        "mov [rdi], rax",
        "mov [rdi + rdx - 8], rax",
        "mov rax, r8",
        "ret",
        "5:",
        "cmp edx, 4",
        "jb 6f",
        "mov [rdi], eax",
        "mov [rdi + rdx - 4], eax",
        "mov rax, r8",
        "ret",
        "6:",
        "test edx, edx",
        "je 7f",
        "mov [rdi], al",
        "mov [rdi + rdx - 1], al",
        "shr edx, 1",
        "mov [rdi + rdx], al",
        "7:",
        "mov rax, r8",
        "ret",
        LONG = const LONG,
    )
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    const ROOM: usize = 1200;

    fn lengths() -> impl Iterator<Item = usize> {
        (0..300).chain([511, 512, 513, 1000, 1023])
    }

    fn numbers() -> Vec<u8> {
        (0..ROOM).map(|at| (at * 7 + at / 251) as u8).collect()
    }

    #[test]
    fn copies_every_length_from_and_to_every_place_in_a_word() {
        let from = numbers();
        for (len, place) in lengths().flat_map(|len| (0..64).map(move |place| (len, place))) {
            let (at, to_at) = (place % 8, 20 + place / 8);
            let mut to = std::vec![0xEE; ROOM];
            let mut wanted = to.clone();
            wanted[to_at..to_at + len].copy_from_slice(&from[at..at + len]);
            let start = to[to_at..].as_mut_ptr();
            // SAFETY: both have room for the longest one.
            let result = unsafe { copy(start.cast(), from[at..].as_ptr().cast(), len) };
            assert!(to == wanted && result == start.cast(), "{len} bytes from {at} to {to_at}");
        }
    }

    #[test]
    fn copies_over_itself_in_both_directions() {
        for (len, distance) in lengths().flat_map(|len| [1, 3, 8, 15, 16, 17, 40, 100].map(|by| (len, by))) {
            for (from, to) in [(5, 5 + distance), (5 + distance, 5)] {
                let mut bytes = numbers();
                let mut wanted = bytes.clone();
                wanted.copy_within(from..from + len, to);
                let start = bytes.as_mut_ptr();
                // SAFETY: both parts are inside.
                let result = unsafe { copy_overlapping(start.add(to).cast(), start.add(from).cast(), len) };
                assert!(bytes == wanted && result.addr() == start.addr() + to, "{len} bytes from {from} to {to}");
            }
        }
    }

    #[test]
    fn fills_every_length_at_every_place_in_a_word() {
        for (len, at) in lengths().flat_map(|len| (0..8).map(move |at| (len, at))) {
            let mut to = numbers();
            let mut wanted = to.clone();
            wanted[at..at + len].fill(0xA5);
            let start = to[at..].as_mut_ptr();
            // SAFETY: there is room for the longest one.
            let result = unsafe { fill(start.cast(), 0x7A5, len) };
            assert!(to == wanted && result == start.cast(), "{len} bytes at {at}");
        }
    }
}
