use core::cell::RefCell;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering::Relaxed};

use super::errors::*;
use super::signals::with_mask;
use super::time::{Time, ms_of, ms_rounded_up, now_ms};
use super::{Arguments, calls};
use crate::descriptors::{listing, programs as open_files};
use crate::futex::{self, Ended};
use crate::timer::Deadline;
use crate::wait::is_interrupted;
use crate::{log, task, timer, user};
use abi::epoll_event;

pub const FOREVER: i64 = -1;
const NAPPERS: usize = 64;

pub static LOGS_POLLS: AtomicBool = AtomicBool::new(false);

/// Who naps is found by the task's number, because a task that is stopped while it naps gives nothing back.
static NAPS: [AtomicBool; NAPPERS] = [const { AtomicBool::new(false) }; NAPPERS];
static NAPPING: AtomicI32 = AtomicI32::new(0);

static TURNS: AtomicU64 = AtomicU64::new(0);
static NAPS_TAKEN: AtomicU64 = AtomicU64::new(0);
static NAPS_ENDED_EARLY: AtomicU64 = AtomicU64::new(0);
static MS_ASKED: AtomicU64 = AtomicU64::new(0);
static NS_NAPPED: AtomicU64 = AtomicU64::new(0);

pub fn naps(task: c_int) -> bool {
    NAPS[task as usize % NAPPERS].load(Relaxed)
}

pub fn is_anyone_napping() -> bool {
    NAPPING.load(Relaxed) > 0
}

fn nap(looks: u32) {
    const TURNS_FIRST: u32 = 8;
    const SHORT_NAPS: u32 = 512;
    if looks < TURNS_FIRST {
        TURNS.fetch_add(1, Relaxed);
        return task::give_way();
    }
    let ms = if looks < SHORT_NAPS { 1 } else { 5 };
    let naps = &NAPS[task::id() as usize % NAPPERS];
    let start = timer::ns();
    naps.store(true, Relaxed);
    NAPPING.fetch_add(1, Relaxed);
    task::sleep_ms(ms);
    NAPPING.fetch_sub(1, Relaxed);
    naps.store(false, Relaxed);
    let napped = timer::ns() - start;
    NAPS_TAKEN.fetch_add(1, Relaxed);
    MS_ASKED.fetch_add(ms, Relaxed);
    NS_NAPPED.fetch_add(napped, Relaxed);
    if napped + 1_000_000 < ms * 1_000_000 {
        NAPS_ENDED_EARLY.fetch_add(1, Relaxed);
    }
}

pub fn look_until<T>(most_ms: i64, mut look: impl FnMut() -> Option<T>, report: impl Fn()) -> Result<Option<T>, Errno> {
    const LONG_MS: i64 = 3000;
    let (start, end) = (timer::ms(), u64::try_from(most_ms).ok().map(Deadline::after_ms));
    let mut looks = 0;
    let mut is_reported = !LOGS_POLLS.load(Relaxed);
    loop {
        if let Some(found) = look() {
            return Ok(Some(found));
        }
        let waited = (timer::ms() - start).cast_signed();
        if end.is_some_and(Deadline::is_over) {
            return Ok(None);
        }
        if is_interrupted() {
            return Err(EINTR);
        }
        if waited > LONG_MS && !is_reported {
            is_reported = true;
            log!("[poll] tid {} has waited for {waited} ms of {most_ms}:", task::id());
            report();
        }
        looks += 1;
        nap(looks);
    }
}

fn poll(a: &Arguments, most_ms: i64) -> Result<usize, Errno> {
    const MOST: usize = 4096;
    const ENTRY: usize = 8;
    let (process, count) = (a.process()?, a.len(1));
    if count > MOST {
        return Err(EINVAL);
    }
    let mut entries = a.output(0, count * ENTRY)?;
    user::read(a.word(0), &mut entries).then_some(()).ok_or(EFAULT)?;
    let entries = RefCell::new(entries);
    let look = || {
        let mut ready_count = 0;
        for [n0, n1, n2, n3, w0, w1, found @ ..] in entries.borrow_mut().as_chunks_mut::<ENTRY>().0 {
            let number = c_int::from_le_bytes([*n0, *n1, *n2, *n3]);
            let wanted = i16::from_le_bytes([*w0, *w1]);
            let ready =
                if number < 0 { 0 } else { open_files::ready(process, number, i32::from(wanted).cast_unsigned()) };
            *found = (ready as u16).to_le_bytes();
            ready_count += usize::from(ready != 0);
        }
        (ready_count > 0).then_some(ready_count)
    };
    let report = || {
        for [n0, n1, n2, n3, ..] in entries.borrow().as_chunks::<ENTRY>().0 {
            listing::report_one(c_int::from_le_bytes([*n0, *n1, *n2, *n3]));
        }
    };
    let count_ready = look_until(most_ms, look, report)?.unwrap_or(0);
    entries.into_inner().give(count * ENTRY).ok_or(EFAULT)?;
    Ok(count_ready)
}

fn timeout(a: &Arguments, at: usize) -> Result<i64, Errno> {
    if a.has(at) { Ok(ms_of(a.read::<Time>(at)?)) } else { Ok(FOREVER) }
}

/// Linux packs these two into 12 bytes.
fn write_event(address: u64, event: &epoll_event) {
    let mut bytes = [0; 12];
    let (events, data) = bytes.split_at_mut(4);
    events.copy_from_slice(&event.events.to_le_bytes());
    data.copy_from_slice(&event.data.to_le_bytes());
    user::write(address, &bytes);
}

fn wait_for_events(a: &Arguments, most_ms: i64) -> Result<usize, Errno> {
    const MOST: usize = 64;
    const SIZE: usize = 12;
    let most = usize::try_from(a.signed(2)).ok().filter(|&most| most > 0).ok_or(EINVAL)?.min(MOST);
    a.can_fill(1, most * SIZE)?;
    let mut events = [epoll_event { events: 0, data: 0 }; MOST];
    let look = || Some(open_files::epoll_events(a.int(0), &mut events[..most])).filter(|&count| count != 0);
    let found = look_until(most_ms, look, || listing::report_one(a.int(0)))?.unwrap_or(0);
    let count = usize::try_from(found).map_err(|_| EBADF)?;
    for (address, event) in (a.word(1)..).step_by(SIZE).zip(&events[..count]) {
        write_event(address, event);
    }
    Ok(count)
}

fn change_epoll(a: &Arguments) -> Result<c_int, Errno> {
    let [events, low, high] = if a.has(3) { a.read::<[c_int; 3]>(3)? } else { [0; 3] }.map(c_int::cast_unsigned);
    let data = u64::from(high) << 32 | u64::from(low);
    Errno::from_linux(open_files::change_epoll(a.int(0), a.int(1), a.int(2), events, data))
}

fn new_epoll(a: &Arguments) -> Result<c_int, Errno> {
    let number = open_files::new_epoll().ok_or(EMFILE)?;
    if a.flag(0, super::files::CLOSE_AT_EXEC) {
        open_files::set_ends_at_exec(number, true);
    }
    Ok(number)
}

fn use_futex(a: &Arguments) -> Result<i64, Errno> {
    const WAIT: c_int = 0;
    const WAKE: c_int = 1;
    const WAIT_UNTIL: c_int = 9;
    const WAKE_SOME: c_int = 10;
    const OPERATION: c_int = 0x7F;
    const REAL_TIME: u64 = 256;
    let (address, value) = (a.word(0), a.int(2));
    let now = a.read::<c_int>(0)?;
    match a.int(1) & OPERATION {
        operation @ (WAIT | WAIT_UNTIL) => {
            if now != value {
                return Err(EAGAIN);
            }
            let most_ms = if a.has(3) {
                let ms = ms_rounded_up(a.read::<Time>(3)?);
                let ms = if operation == WAIT_UNTIL { ms.saturating_sub(now_ms(a.flag(1, REAL_TIME))) } else { ms };
                Some(ms.max(0) as u64)
            } else {
                None
            };
            if !address.is_multiple_of(4) {
                return Err(EINVAL);
            }
            match futex::wait(a.process()?, address, value, most_ms) {
                Ended::Woken => Ok(0),
                Ended::WasDifferent => Err(EAGAIN),
                Ended::TimeIsOver => Err(ETIMEDOUT),
                Ended::Interrupted => Err(EINTR),
            }
        }
        WAKE | WAKE_SOME => Ok(futex::futex(address, WAKE, value, FOREVER).max(0)),
        _ => Err(ENOSYS),
    }
}

calls! {
    poll 7 waits |a| => poll(a, a.signed(2))?;
    sched_yield 24 |_a| => task::give_way();
    futex 202 |a| => use_futex(a)?;
    epoll_create 213 |a| => { if a.int(0) <= 0 { return Err(EINVAL) }; open_files::new_epoll().ok_or(EMFILE)? };
    epoll_wait 232 waits |a| => wait_for_events(a, a.signed(3))?;
    epoll_ctl 233 |a| => change_epoll(a)?;
    ppoll 271 waits |a| => with_mask(a, 3, |a| poll(a, timeout(a, 2)?))?;
    epoll_pwait 281 waits |a| => with_mask(a, 4, |a| wait_for_events(a, a.signed(3)))?;
    epoll_create1 291 |a| => new_epoll(a)?;
    epoll_pwait2 441 waits |a| => with_mask(a, 4, |a| wait_for_events(a, timeout(a, 3)?))?;
}

pub fn log_naps() {
    let [turns, naps, early, asked, napped] =
        [&TURNS, &NAPS_TAKEN, &NAPS_ENDED_EARLY, &MS_ASKED, &NS_NAPPED].map(|count| count.load(Relaxed));
    log!(
        "[perf] poll and epoll gave way {turns} times and napped {naps} times: {asked} ms asked, {} ms slept, \
         {early} woken early",
        napped / 1_000_000
    );
}
