use core::arch::asm;
use core::panic::PanicInfo;

use crate::console;

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    console::start_panic();
    console::print(format_args!("\n*** RUST {info}\n"));
    // SAFETY: the invalid opcode enters the exception path, which stops the other cores, prints a backtrace and halts.
    unsafe { asm!("ud2", options(noreturn)) }
}
