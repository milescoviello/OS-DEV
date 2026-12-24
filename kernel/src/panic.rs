use core::arch::asm;
use core::fmt::{self, Write};
use core::panic::PanicInfo;

use crate::bindings::{console_panic_mode, console_write_n};

struct Console;

impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // SAFETY: the pointer and length describe `text`, and the console only reads it.
        unsafe { console_write_n(text.as_ptr().cast(), text.len() as u64) };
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
