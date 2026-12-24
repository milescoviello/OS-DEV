use core::panic::PanicInfo;

use crate::println;
use crate::runtime::exit_after_panic;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("{info}");
    exit_after_panic()
}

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
