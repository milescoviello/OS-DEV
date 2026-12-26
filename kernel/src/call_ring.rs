use core::ffi::c_long;
use core::mem::offset_of;

use crate::descriptors::{Refusal, code, transfer};
use crate::files::{self, Path};
use crate::net::programs::ping_gateway;
use crate::processes::{Process, rights};
use crate::{cpu, random, task, timer, user};
use abi::{io_cqe, io_ring, io_sqe};

const ENTRIES: u32 = 16;
const STOPS_CHAIN: u32 = 1 << 0;
const FAILED: i64 = -1;

const NOTHING: u32 = 0;
const READ_FILE: u32 = 1;
const WRITE_FILE: u32 = 2;
const PING: u32 = 3;
const SLEEP: u32 = 4;
const RANDOM: u32 = 5;
const READ: u32 = 6;
const WRITE: u32 = 7;

/// A pledge that forbids a call has to forbid it here too, or the ring would be a way around it.
fn is_allowed(process: Process, operation: u32) -> bool {
    let needed = match operation {
        READ_FILE => rights::RPATH,
        WRITE_FILE => rights::WPATH,
        PING => rights::INET,
        _ => rights::STDIO,
    };
    rights::has_promised(process, needed)
}

fn run(entry: &io_sqe, process: Process) -> Option<i64> {
    is_allowed(process, entry.op).then_some(())?;
    let len = entry.c as usize;
    let path = |access| {
        let path = user::text(entry.a, Path::MOST)?;
        rights::may_open(process, &path, access).then_some(path)
    };
    Some(match entry.op {
        NOTHING => 0,
        READ_FILE => {
            let path = path(rights::READ)?;
            let read = |out: &mut [u8], done| files::read_at(&path, done as u64, out).map_err(|_| Refusal::Failed);
            user::fill_in_parts(entry.b, len, read).ok()? as i64
        }
        WRITE_FILE => files::write(&path(rights::WRITE)?, &user::input(entry.b, len)?).ok()? as i64,
        PING => ping_gateway()? as i64,
        SLEEP => {
            task::sleep_ms((entry.a / timer::TICK_MS + 1) * timer::TICK_MS);
            0
        }
        RANDOM if len > 0 => {
            let mut out = user::output(entry.b, len)?;
            random::fill(&mut out);
            out.give_all()?;
            entry.c.cast_signed()
        }
        READ => {
            code(user::fill_in_parts(entry.b, len, |out, done| transfer::read_part(entry.a as i32, out, done == 0)))
        }
        WRITE => code(user::take_in_parts(entry.b, len, |data, _| transfer::write(entry.a as i32, data))),
        _ => return None,
    })
}

struct Ring(u64);

impl Ring {
    fn index(&self, offset: usize) -> Option<u32> {
        let mut bytes = [0; 4];
        user::read(self.0 + offset as u64, &mut bytes).then(|| u32::from_le_bytes(bytes))
    }

    fn set_index(&self, offset: usize, value: u32) -> Option<()> {
        user::write(self.0 + offset as u64, &value.to_le_bytes()).then_some(())
    }

    fn entry(&self, at: u32) -> Option<io_sqe> {
        let at = offset_of!(io_ring, sqe) + (at % ENTRIES) as usize * size_of::<io_sqe>();
        let mut bytes = [0; size_of::<io_sqe>()];
        // SAFETY: an entry is plain numbers, so any bytes are one.
        user::read(self.0 + at as u64, &mut bytes).then(|| unsafe { core::mem::transmute(bytes) })
    }

    fn finish(&self, user_data: u64, result: i64) -> Option<()> {
        let (head, tail) = (self.index(offset_of!(io_ring, cq_head))?, self.index(offset_of!(io_ring, cq_tail))?);
        if tail.wrapping_sub(head) < ENTRIES {
            let at = offset_of!(io_ring, cqe) + (tail % ENTRIES) as usize * size_of::<io_cqe>();
            let [entry, half] = [self.0 + at as u64, self.0 + at as u64 + 8];
            user::write(entry, &user_data.to_le_bytes()).then_some(())?;
            user::write(half, &result.to_le_bytes()).then_some(())?;
            self.set_index(offset_of!(io_ring, cq_tail), tail.wrapping_add(1))?;
        }
        Some(())
    }

    fn run_all(&self) -> Option<c_long> {
        let process = Process::current()?;
        cpu::enable_interrupts();
        let (first, end) = (self.index(offset_of!(io_ring, sq_head))?, self.index(offset_of!(io_ring, sq_tail))?);
        let count = end.wrapping_sub(first).min(ENTRIES);
        let mut chain_has_failed = false;
        for at in 0..count {
            let entry = self.entry(first.wrapping_add(at))?;
            let result = if chain_has_failed { FAILED } else { run(&entry, process).unwrap_or(FAILED) };
            chain_has_failed = result < 0 && entry.flags & STOPS_CHAIN != 0;
            self.finish(entry.user_data, result)?;
        }
        self.set_index(offset_of!(io_ring, sq_head), first.wrapping_add(count))?;
        Some(count.into())
    }
}

pub fn io_uring_enter(ring: u64) -> c_long {
    if user::prepare_write(ring, size_of::<io_ring>() as u64) { Ring(ring).run_all().unwrap_or(-1) } else { -1 }
}
