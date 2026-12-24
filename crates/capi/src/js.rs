use core::ffi::{c_char, c_int};

use js::{Engine, Host};

use crate::bindings::{rtc_now, rtc_time};
use crate::export;
use crate::memory::{Buffer, text};

const MEMORY: usize = 16 << 20;

struct Program;

pub fn clock() -> [i64; 6] {
    let mut now = rtc_time { sec: 0, min: 0, hour: 0, day: 1, month: 1, year: 1970 };
    // SAFETY: fills the structure in.
    unsafe { rtc_now(&raw mut now) };
    [now.year, now.month, now.day, now.hour, now.min, now.sec].map(i64::from)
}

pub fn random_seed() -> u64 {
    // SAFETY: every x86-64 processor has a time-stamp counter.
    unsafe { core::arch::x86_64::_rdtsc() }
}

impl Host for Program {
    fn clock(&mut self) -> [i64; 6] {
        clock()
    }

    fn random_seed(&mut self) -> u64 {
        random_seed()
    }
}

export! {
    unsafe fn js_run(source: *const c_char, out: *mut c_char, max: c_int) -> c_int {
        let out = Buffer::new(out, max);
        let outcome = Engine::new(Program, MEMORY).run(text(source), out.room());
        out.set(&outcome.output);
        if outcome.failed { -1 } else { outcome.output.len() as c_int }
    }
}
