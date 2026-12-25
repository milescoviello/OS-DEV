#![no_std]
#![no_main]

use ulib::calls::{WITH_POINTERS, call, is_failure};
use ulib::println;

const NOT_MAPPED: u64 = 0x100;
const TOO_LOW: u64 = 8;
const OF_THE_KERNEL: u64 = 0xFFFF_8000_0000_0100;

#[unsafe(no_mangle)]
extern "C" fn main() -> i32 {
    let mut first = 0;
    for &number in WITH_POINTERS {
        for bad in [NOT_MAPPED, TOO_LOW, OF_THE_KERNEL] {
            // SAFETY: none of these addresses belongs to the program.
            let result = unsafe { call(number, [bad; 6]) };
            if !is_failure(number, result) {
                println!("call {number} answers {result} for {bad:#x}");
                first = if first == 0 { number as i32 } else { first };
            }
        }
    }
    first
}
