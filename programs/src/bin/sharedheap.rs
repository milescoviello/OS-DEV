#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use ulib::{print, process, sleep_ms, thread};

const THREADS: u8 = 4;
const ROUNDS: usize = 4000;

static FINISHED: AtomicU32 = AtomicU32::new(0);
static DAMAGED: AtomicU32 = AtomicU32::new(0);

fn use_heap(mark: u8) {
    const KEPT: usize = 16;
    let mut blocks: Vec<Vec<u8>> = vec![Vec::new(); KEPT];
    for round in 0..ROUNDS {
        let block = &mut blocks[round % KEPT];
        if block.iter().any(|&byte| byte != mark) {
            DAMAGED.fetch_add(1, Relaxed);
        }
        *block = vec![mark; 1 + round * 7 % 900];
    }
    FINISHED.fetch_add(1, Relaxed);
}

fn run() -> i32 {
    const STACK: usize = 64 << 10;
    process::promise_only("stdio thread");
    for mark in 1..THREADS {
        if thread::spawn(STACK, move || use_heap(mark)).is_none() {
            print!("sharedheap: no thread\n");
            return 1;
        }
    }
    use_heap(0);
    while FINISHED.load(Relaxed) < THREADS.into() {
        sleep_ms(10);
    }
    DAMAGED.load(Relaxed).min(100) as i32
}

ulib::main!(run);
