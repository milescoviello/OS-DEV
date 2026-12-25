use capi::export;

use super::name;
use crate::log;
use crate::processes::run_embedded;

const MOST_MS: u64 = 20_000;

fn share_heap() {
    match run_embedded(b"sharedheap", b"", MOST_MS) {
        Some(0) => log!("[ ok ] threads: four share a heap after promising only stdio and thread"),
        result => log!("[FAIL] threads: the program whose threads share a heap ended with {result:?}"),
    }
}

fn test_features() {
    const MOST_MS: u64 = 120_000;
    match run_embedded(b"featuretest", b"all", MOST_MS) {
        Some(0) => log!("[ ok ] features: every test in featuretest passed"),
        result => log!("[FAIL] features: featuretest ended with {result:?}"),
    }
}

fn run() {
    match run_embedded(b"badcalls", b"", MOST_MS) {
        Some(0) => log!("[ ok ] native calls: bad pointers are refused"),
        Some(number @ 1..) => log!("[FAIL] native calls: {} accepted a bad pointer", name(number as u64)),
        result => log!("[FAIL] native calls: the program with the bad pointers ended with {result:?}"),
    }
}

export! {
    fn native_calls_selftest() { run(); share_heap(); }
    fn feature_selftest() { test_features() }
}
