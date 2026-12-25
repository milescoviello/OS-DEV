#![no_std]
#![no_main]

use core::arch::asm;
use core::ptr::read_volatile;

static TEXT: [u8; 5] = *b"moved";
static POINTER: &[u8; 5] = &TEXT;

const EXIT: u64 = 2;
const MOVED: u64 = 7;

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    // SAFETY: the loader has to correct this pointer, or the program ends here.
    let is_moved = unsafe { read_volatile(&raw const POINTER) } == b"moved";
    // SAFETY: the call ends the program.
    unsafe { asm!("int 0x80", in("rax") EXIT, in("rdi") if is_moved { MOVED } else { 1 }, options(noreturn)) }
}

#[panic_handler]
fn stop(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
