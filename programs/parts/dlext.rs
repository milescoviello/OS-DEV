#![no_std]

unsafe extern "C" {
    safe fn base_mul(a: i32, b: i32) -> i32;
}

#[unsafe(no_mangle)]
pub extern "C" fn ext_mac(a: i32, b: i32, c: i32) -> i32 {
    base_mul(a, b).wrapping_add(c)
}

#[panic_handler]
fn stop(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
