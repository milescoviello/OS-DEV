#![no_std]

use core::arch::{asm, naked_asm};
use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::ptr::null_mut;
use core::slice;

use ulib::calls::*;
use ulib::runtime::HEAP;
use ulib::{console, keys, program};

unsafe extern "C" {
    safe fn main() -> c_int;
}

extern "C" fn start_program() -> ! {
    program::exit(main())
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
extern "C" fn _start() -> ! {
    naked_asm!("and rsp, -16", "call {}", sym start_program)
}

macro_rules! calls {
    ($($name:ident($($argument:ident: $ty:ty),*) -> $result:ty = $number:ident $(after $first:literal)?;)*) => {$(
        /// # Safety
        /// Every pointer points to as many bytes as the call reads or writes.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name($($argument: $ty),*) -> $result {
            let given: &[u64] = &[$($first,)? $($argument as u64),*];
            let mut words = [0; 6];
            words[..given.len()].copy_from_slice(given);
            // SAFETY: passed on to the caller.
            unsafe { call($number, words) as $result }
        }
    )*};
}

calls! {
    sys_clear() -> c_int = SYS_clear;
    sys_getarg(room: *mut c_char, most: c_int) -> c_int = SYS_getarg;
    sys_getkbevent() -> c_int = SYS_getkbevent;
    sys_gfx_blit(pixels: *const c_void) -> c_int = SYS_gfx_blit;
    sys_gfx_init(width: c_int, height: c_int) -> c_int = SYS_gfx_init;
    sys_list(room: *mut c_void, len: c_ulong) -> c_long = SYS_list after 0;
    sys_pcm_avail() -> c_int = SYS_pcm_avail;
    sys_pcm_stream(frames: *const c_void, count: c_int) -> c_int = SYS_pcm_stream;
    sys_pollkey() -> c_int = SYS_pollkey;
    sys_readfile(name: *const c_char, room: *mut c_void, len: c_ulong) -> c_long = SYS_readfile;
    sys_setcolor(color: c_int) -> c_int = SYS_setcolor;
    sys_setkbmode(is_raw: c_int) -> c_int = SYS_setkbmode;
    sys_sleep(ms: c_int) -> c_int = SYS_sleep;
    sys_uptime_ms() -> c_ulong = SYS_uptime_ms;
    sys_write(descriptor: c_int, bytes: *const c_void, len: c_ulong) -> c_long = SYS_write;
    sys_writefile(name: *const c_char, bytes: *const c_void, len: c_ulong) -> c_long = SYS_writefile;
}

#[unsafe(no_mangle)]
extern "C" fn sys_exit(code: c_int) -> ! {
    program::exit(code)
}

/// # Safety
/// Both point to a number or are null.
#[unsafe(no_mangle)]
unsafe extern "C" fn sys_mouse_rel(right: *mut c_int, down: *mut c_int) {
    let moves = keys::mouse_moves();
    // SAFETY: passed on to the caller.
    let places = unsafe { [right.as_mut(), down.as_mut()] };
    for (place, value) in places.into_iter().zip(moves) {
        if let Some(place) = place {
            *place = value;
        }
    }
}

/// The programs bring a `strlen` of their own, and the compiler would call it for a loop here.
///
/// # Safety
/// `text` ends with a zero.
unsafe fn text_len(text: *const c_char) -> usize {
    let left: usize;
    // SAFETY: passed on to the caller.
    unsafe {
        asm!("repne scasb", inout("rcx") usize::MAX => left, inout("rdi") text => _, in("al") 0_u8, options(nostack, readonly))
    };
    !left - 1
}

/// # Safety
/// `text` ends with a zero.
#[unsafe(no_mangle)]
unsafe extern "C" fn print(text: *const c_char) {
    // SAFETY: passed on to the caller.
    console::write(unsafe { slice::from_raw_parts(text.cast(), text_len(text)) });
}

/// # Safety
/// `room` points to `len` writable bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn readline(room: *mut c_char, len: c_int) -> c_int {
    let Some(most) = usize::try_from(len).ok().and_then(|len| len.checked_sub(1)) else { return 0 };
    // SAFETY: passed on to the caller.
    let room = unsafe { slice::from_raw_parts_mut(room.cast::<u8>(), most + 1) };
    let len = console::read_line(&mut room[..most]).len();
    room[len] = 0;
    len as c_int
}

#[unsafe(no_mangle)]
extern "C" fn malloc(bytes: c_ulong) -> *mut c_void {
    HEAP.allocate(bytes as usize).cast()
}

#[unsafe(no_mangle)]
extern "C" fn calloc(count: c_ulong, bytes: c_ulong) -> *mut c_void {
    let Some(bytes) = count.checked_mul(bytes) else { return null_mut() };
    let start = malloc(bytes);
    if !start.is_null() {
        // SAFETY: the block has that many bytes.
        unsafe { start.write_bytes(0, bytes as usize) };
    }
    start
}

/// # Safety
/// `start` is null or came from one of these functions, and nothing uses it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn free(start: *mut c_void) {
    if !start.is_null() {
        // SAFETY: passed on to the caller.
        unsafe { HEAP.free(start.cast()) };
    }
}

/// # Safety
/// As for `free`, unless the result is null.
#[unsafe(no_mangle)]
unsafe extern "C" fn realloc(start: *mut c_void, bytes: c_ulong) -> *mut c_void {
    if start.is_null() {
        return malloc(bytes);
    }
    if bytes == 0 {
        // SAFETY: passed on to the caller.
        unsafe { free(start) };
        return null_mut();
    }
    // SAFETY: passed on to the caller.
    unsafe { HEAP.resize(start.cast(), bytes as usize) }.cast()
}
