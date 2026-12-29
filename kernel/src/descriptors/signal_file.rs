use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::kinds::{Caller, File, Refusal, Step};
use super::polling::Again;
use crate::processes::{Process, wait};
use crate::signals::{self, CHILD, Sent};
use crate::wait::Wait;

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
fn fill(record: &mut [u8], sent: &Sent, process: Process) {
    const RETURNS_AND_KEEPS_ALL: i32 = 0x0100_000F;
    const ANY_CHILD: i32 = 0;
    record.fill(0);
    let [process_id, user] = [sent.who as i32, (sent.who >> 32) as i32];
    let mut fields =
        [(0, sent.signal.number()), (8, sent.code), (12, process_id), (16, user), (40, 0), (44, sent.value as i32)];
    if sent.signal == CHILD {
        let ended = wait::wait_for_kind(process, ANY_CHILD, 0, RETURNS_AND_KEEPS_ALL).ok().flatten();
        let found = wait::details(ended.as_ref());
        (fields[1].1, fields[2].1, fields[4].1) = (found.si_code, found.si_pid, found.si_status);
    }
    for (at, value) in fields {
        record[at..at + 4].copy_from_slice(&value.to_ne_bytes());
    }
    record[48..56].copy_from_slice(&sent.value.to_ne_bytes());
}

impl File for Signals {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        let mut len = 0;
        for record in out.as_chunks_mut::<RECORD>().0 {
            let Some(sent) = signals::take_for_descriptor(by.process, self.0.load(Relaxed)) else { break };
            fill(record, &sent, by.process);
            len += RECORD;
        }
        match len {
            _ if out.len() < RECORD => Step::Done(Err(Refusal::NotPossible)),
            0 => Step::Hearing { again: self.hear(0, by.wait == Wait::Join) },
            _ => {
                signals::hear(false);
                Step::Done(Ok(len))
            }
        }
    }

    fn can_read(&self, process: Process) -> bool {
        signals::has_for_descriptor(process, self.0.load(Relaxed))
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        signals::hear(joins);
        Again::WhenWoken
    }

    fn times_changed(&self) -> u32 {
        signals::times_changed()
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "signals {:#x}", self.0.load(Relaxed))
    }
}
