use core::ffi::{c_int, c_long, c_ulong};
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

    pub fn faults(&self) -> u64 {
        self.minor_faults.load(Relaxed) + self.major_faults.load(Relaxed)
    }
}

export! {
    fn app_io_account(is_write: c_int, len: c_long) {
        if let (Some(process), Ok(len)) = (Process::current(), u64::try_from(len)) {
            let activity = activity(process);
            if is_write != 0 { &activity.written } else { &activity.read }.fetch_add(len, Relaxed);
        }
    }
    fn app_count_lx_syscall(number: c_ulong) {
        let Some(process) = Process::current() else { return };
        let activity = activity(process);
        activity.calls.fetch_add(1, Relaxed);
        if let Some(count) = activity.since_last_look.get(number as usize) {
            count.fetch_add(1, Relaxed);
        }
    }
}

export! {
    unsafe fn app_self_faults(minor: *mut u64, major: *mut u64) {
        let counts = Process::current().map(activity);
        let of = |count: fn(&Activity) -> &AtomicU64| counts.map_or(0, |counts| count(counts).load(Relaxed));
        minor.write(of(|counts| &counts.minor_faults));
        major.write(of(|counts| &counts.major_faults));
    }
}
