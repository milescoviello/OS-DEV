use core::panic::PanicInfo;

use crate::bindings::sys_exit;
use crate::println;

const EXIT_PANIC: i32 = 101;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    loop {
        // SAFETY: takes a plain number and does not return.
        unsafe { sys_exit(EXIT_PANIC) }
    }
}

// The precompiled core library names this for unwinding, which never happens with panic = "abort".
#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}

#[macro_export]
macro_rules! main {
    ($body:path) => {
        #[unsafe(no_mangle)]
        extern "C" fn main() -> i32 {
            match $body() {
                Ok(()) => 0,
                Err(error) => {
                    $crate::println!("{}: {error:?}", env!("CARGO_BIN_NAME"));
                    1
                }
            }
        }
    };
}
