use core::ffi::c_ulong;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use capi::export;

use super::{MOST, Process};

pub const CALLS: usize = 460;

pub struct Activity {
    pub minor_faults: AtomicU64,
    pub major_faults: AtomicU64,
    pub read: AtomicU64,
    pub written: AtomicU64,
    pub calls: AtomicU64,
    pub since_last_look: [AtomicU32; CALLS],
}

static ACTIVITY: [Activity; MOST] = [const { Activity::new() }; MOST];

pub fn activity(process: Process) -> &'static Activity {
    &ACTIVITY[process.slot()]
}

impl Activity {
    const fn new() -> Self {
        Self {
            minor_faults: AtomicU64::new(0),
            major_faults: AtomicU64::new(0),
            read: AtomicU64::new(0),
            written: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            since_last_look: [const { AtomicU32::new(0) }; CALLS],
        }
    }

    pub fn start(&self) {
        for count in [&self.minor_faults, &self.major_faults, &self.read, &self.written, &self.calls] {
            count.store(0, Relaxed);
        }
        self.since_last_look.iter().for_each(|count| count.store(0, Relaxed));
    }

    pub fn minor_and_major_faults(&self) -> [u64; 2] {
        [&self.minor_faults, &self.major_faults].map(|count| count.load(Relaxed))
    }

    pub fn faults(&self) -> u64 {
        self.minor_faults.load(Relaxed) + self.major_faults.load(Relaxed)
    }
}

pub fn count_transfer(process: Process, is_write: bool, len: u64) {
    let activity = activity(process);
    if is_write { &activity.written } else { &activity.read }.fetch_add(len, Relaxed);
}

export! {
    fn app_count_lx_syscall(number: c_ulong) {
        let Some(process) = Process::current() else { return };
        let activity = activity(process);
        activity.calls.fetch_add(1, Relaxed);
        if let Some(count) = activity.since_last_look.get(number as usize) {
            count.fetch_add(1, Relaxed);
        }
    }
}
