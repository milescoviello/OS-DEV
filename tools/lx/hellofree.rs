#![no_std]
#![no_main]

use core::arch::{asm, naked_asm};
use core::panic::PanicInfo;

fn call(number: usize, a: usize, b: usize, c: usize) {
    // SAFETY: both calls of this program only read its text.
    unsafe {
        asm!("syscall", in("rax") number, in("rdi") a, in("rsi") b, in("rdx") c, lateout("rax") _, out("rcx") _, out("r11") _);
    }
}

extern "C" fn run() -> ! {
    const TEXT: &str = "HELLOFREE: ALL PASSED (no library, no start files)\n";
    call(1, 1, TEXT.as_ptr().addr(), TEXT.len());
    loop {
        call(231, 42, 0, 0);
    }
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
extern "C" fn _start() -> ! {
    naked_asm!("and rsp, -16", "call {}", sym run)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}
