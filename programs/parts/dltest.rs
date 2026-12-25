#![no_std]

use core::ptr::read_volatile;

static ADDED: i32 = 2;
static POINTER: extern "C" fn(i32) -> i32 = greet;

#[unsafe(no_mangle)]
pub extern "C" fn greet(number: i32) -> i32 {
    // SAFETY: reads a constant, which the compiler must not know for this test.
    number + unsafe { read_volatile(&raw const ADDED) }
}

#[unsafe(no_mangle)]
pub extern "C" fn answer() -> i64 {
    // SAFETY: as in `greet`.
    40 + i64::from(unsafe { read_volatile(&raw const POINTER) }(0))
}

#[panic_handler]
fn stop(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
