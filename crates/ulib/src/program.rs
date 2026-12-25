use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Debug;

use crate::calls::{ask, call};
use abi::{SYS_exit, SYS_getarg};

pub fn exit(code: i32) -> ! {
    loop {
        ask(SYS_exit, [i64::from(code).cast_unsigned()]);
    }
}

pub fn argument() -> Vec<u8> {
    const ROOM: usize = 4096;
    let mut argument = vec![0; ROOM];
    // SAFETY: the kernel writes at most that many bytes there.
    let len = unsafe { call(SYS_getarg, [argument.as_mut_ptr().addr() as u64, ROOM as u64, 0, 0, 0, 0]) };
    argument.truncate(usize::try_from(len).unwrap_or(0));
    argument
}

pub trait Outcome {
    fn code(self, program: &str) -> i32;
}

impl Outcome for () {
    fn code(self, _: &str) -> i32 {
        0
    }
}

impl Outcome for i32 {
    fn code(self, _: &str) -> i32 {
        self
    }
}

impl<E: Debug> Outcome for Result<(), E> {
    fn code(self, program: &str) -> i32 {
        match self {
            Ok(()) => 0,
            Err(error) => {
                crate::println!("{program}: {error:?}");
                1
            }
        }
    }
}

/// The kernel starts a program with an aligned stack, but a function expects one that a call has moved by 8 bytes.
#[macro_export]
macro_rules! main {
    ($body:path) => {
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        extern "C" fn _start() -> ! {
            extern "C" fn start_program() -> ! {
                $crate::program::exit($crate::program::Outcome::code($body(), env!("CARGO_BIN_NAME")))
            }
            core::arch::naked_asm!("and rsp, -16", "call {}", sym start_program)
        }
    };
}
