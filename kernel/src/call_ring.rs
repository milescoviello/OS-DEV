use core::ffi::{c_long, c_void};
use core::mem::offset_of;

use capi::export;

use crate::bindings::{
    app_current, app_fd_read, app_fd_write, app_is_pledged, app_promises, app_t, app_unveil_ok, io_cqe, io_ring,
    io_sqe, net_ping_gateway, vfs_read, vfs_write,
};
use crate::{cpu, random, task, timer, user};

const ENTRIES: u32 = 16;
const LONGEST_PATH: u64 = 16 << 20;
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

const MAY_DO_BASICS: u32 = 1 << 0;
const MAY_READ_FILES: u32 = 1 << 1;
const MAY_WRITE_FILES: u32 = 1 << 2;
const MAY_USE_NETWORK: u32 = 1 << 3;

/// A pledge that forbids a call has to forbid it here too, or the ring would be a way around it.
fn is_allowed(program: *mut app_t, operation: u32) -> bool {
    let needed = match operation {
        READ_FILE => MAY_READ_FILES,
        WRITE_FILE => MAY_WRITE_FILES,
        PING => MAY_USE_NETWORK,
        _ => MAY_DO_BASICS,
    };
    // SAFETY: `program` is null or the running one.
    program.is_null() || unsafe { app_is_pledged(program) == 0 || app_promises(program) & needed != 0 }
}

fn may_open(program: *mut app_t, path: u64, writes: bool) -> bool {
    // SAFETY: the path was checked to be a string that the program may read.
    user::has_end(path, LONGEST_PATH)
        && unsafe { app_unveil_ok(program, core::ptr::with_exposed_provenance(path as usize), writes.into()) != 0 }
}

fn run(entry: &io_sqe, program: *mut app_t) -> i64 {
    if !is_allowed(program, entry.op) {
        return FAILED;
    }
    let buffer = core::ptr::with_exposed_provenance_mut::<c_void>(entry.b as usize);
    let path = core::ptr::with_exposed_provenance(entry.a as usize);
    let has_buffer = || user::is_range_ready(entry.b, entry.c);
    // SAFETY: each buffer and path was checked to belong to the program.
    unsafe {
        match entry.op {
            NOTHING => 0,
            READ_FILE if has_buffer() && may_open(program, entry.a, false) => vfs_read(path, buffer, entry.c),
            WRITE_FILE if has_buffer() && may_open(program, entry.a, true) => vfs_write(path, buffer, entry.c),
            PING => net_ping_gateway().into(),
            SLEEP => {
                task::sleep_ms((entry.a / timer::TICK_MS + 1) * timer::TICK_MS);
                0
            }
            RANDOM if entry.c != 0 && has_buffer() => {
                random::fill(capi::memory::zeroed(buffer.cast(), entry.c as usize));
                entry.c as i64
            }
            READ if has_buffer() => app_fd_read(entry.a as i32, buffer, entry.c),
            WRITE if has_buffer() => app_fd_write(entry.a as i32, buffer, entry.c),
            _ => FAILED,
        }
    }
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
        // SAFETY: only reads which program runs this.
        let program = unsafe { app_current() };
        cpu::enable_interrupts();
        let (first, end) = (self.index(offset_of!(io_ring, sq_head))?, self.index(offset_of!(io_ring, sq_tail))?);
        let count = end.wrapping_sub(first).min(ENTRIES);
        let mut chain_has_failed = false;
        for at in 0..count {
            let entry = self.entry(first.wrapping_add(at))?;
            let result = if chain_has_failed { FAILED } else { run(&entry, program) };
            chain_has_failed = result < 0 && entry.flags & STOPS_CHAIN != 0;
            self.finish(entry.user_data, result)?;
        }
        self.set_index(offset_of!(io_ring, sq_head), first.wrapping_add(count))?;
        Some(count.into())
    }
}

export! {
    fn io_uring_enter(ring: u64) -> c_long {
        if user::is_range_ready(ring, size_of::<io_ring>() as u64) { Ring(ring).run_all().unwrap_or(-1) } else { -1 }
    }
}
