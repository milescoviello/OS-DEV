use capi::export;

use super::name;
use crate::log;
use crate::processes::run_embedded;

fn run() {
    const MOST_MS: u64 = 20_000;
    match run_embedded(b"badcalls", MOST_MS) {
        Some(0) => log!("[ ok ] native calls: bad pointers are refused"),
        Some(number @ 1..) => log!("[FAIL] native calls: {} accepted a bad pointer", name(number as u64)),
        result => log!("[FAIL] native calls: the program with the bad pointers ended with {result:?}"),
    }
}

export! {
    fn native_calls_selftest() { run() }
}
