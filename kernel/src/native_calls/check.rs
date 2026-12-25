use capi::export;

use super::name;
use crate::log;
use crate::processes::run_embedded;

const MOST_MS: u64 = 20_000;

fn share_heap() {
    match run_embedded(b"sharedheap", MOST_MS) {
        Some(0) => log!("[ ok ] threads: four share a heap after promising only stdio and thread"),
        result => log!("[FAIL] threads: the program whose threads share a heap ended with {result:?}"),
    }
}

fn run() {
    match run_embedded(b"badcalls", MOST_MS) {
        Some(0) => log!("[ ok ] native calls: bad pointers are refused"),
        Some(number @ 1..) => log!("[FAIL] native calls: {} accepted a bad pointer", name(number as u64)),
        result => log!("[FAIL] native calls: the program with the bad pointers ended with {result:?}"),
    }
}

export! {
    fn native_calls_selftest() { run(); share_heap(); }
}
