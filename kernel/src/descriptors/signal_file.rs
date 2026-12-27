use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::kinds::{Caller, FAILED, File, Step};
use crate::processes::{Process, wait};
use crate::signals::{self, CHILD, Signal};

const RECORD: usize = 128;

/// A program reads its signals here instead of being interrupted by them.
pub struct Signals(AtomicU64);

impl Signals {
    pub fn new(wanted: u64) -> Self {
        Self(AtomicU64::new(wanted))
    }

    pub fn change(&self, wanted: u64) {
        self.0.store(wanted, Relaxed);
    }
}

/// A program that waits for its children reads here which one has ended, before it asks for its result.
fn fill(record: &mut [u8], signal: Signal, process: Process) {
    const RETURNS_AND_KEEPS_ALL: i32 = 0x0100_000F;
    const ANY_CHILD: i32 = 0;
    record.fill(0);
    let ended =
        (signal == CHILD).then(|| wait::wait_for_kind(process, ANY_CHILD, 0, RETURNS_AND_KEEPS_ALL).ok()).flatten();
    let found = wait::details(ended.flatten().as_ref());
    let fields = [(0, signal.number()), (8, found.si_code), (12, found.si_pid), (40, found.si_status)];
    for (at, value) in fields {
        record[at..at + 4].copy_from_slice(&value.to_ne_bytes());
    }
}

impl File for Signals {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        const LOOK_AGAIN_MS: u64 = 5;
        let mut len = 0;
        for record in out.as_chunks_mut::<RECORD>().0 {
            let Some(signal) = signals::take_for_descriptor(by.process, self.0.load(Relaxed)) else { break };
            fill(record, signal, by.process);
            len += RECORD;
        }
        match len {
            _ if out.len() < RECORD => FAILED,
            0 => Step::LookAgain { after_ms: LOOK_AGAIN_MS },
            _ => Step::Done(Ok(len)),
        }
    }

    fn can_read(&self, process: Process) -> bool {
        signals::has_for_descriptor(process, self.0.load(Relaxed))
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "signals {:#x}", self.0.load(Relaxed))
    }
}
