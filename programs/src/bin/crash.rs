#![no_std]
#![no_main]

use core::arch::asm;
use core::hint::black_box;

use ulib::{print, program};

fn fill_stack(depth: u64) -> u64 {
    let room = black_box([depth; 128]);
    let deeper = if black_box(true) { fill_stack(depth + 1) } else { 0 };
    deeper + black_box(room)[depth as usize % 128]
}

fn run() -> i32 {
    let mut room = [0; 23];
    if program::argument(&mut room).starts_with(b"s") {
        print!("crash: overflowing the user stack (must fault on the guard page)...\n");
        return fill_stack(0) as i32;
    }
    print!("crash: writing some recognizable values, then dereferencing NULL...\n");
    let marker = black_box(0xC0_FFEE_u64);
    // SAFETY: nothing is mapped at 0, so this ends the program.
    unsafe { asm!("mov dword ptr [{}], 0x1234", in(reg) 0_u64) };
    black_box(marker) as i32
}

ulib::main!(run);
