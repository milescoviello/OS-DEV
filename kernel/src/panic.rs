use core::arch::asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;

use crate::bindings::console_panic_mode;
use crate::console;

struct Console;

impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        console::write(text.as_bytes());
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // SAFETY: panic mode stops the console from waiting for a lock this core may already hold.
    unsafe { console_panic_mode() };
    let _ = writeln!(Console, "\n*** RUST {info}");
    // SAFETY: the invalid opcode enters the exception path, which stops the other cores, prints a backtrace and halts.
    unsafe { asm!("ud2", options(noreturn)) }
}
