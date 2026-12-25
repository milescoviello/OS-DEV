#![no_std]

#[unsafe(no_mangle)]
pub extern "C" fn base_mul(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b)
}

#[panic_handler]
fn stop(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
