use alloc::vec::Vec;
use core::cell::RefCell;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::errors::*;
use super::files::CLOSE_AT_EXEC;
use super::signals::with_mask;
use super::time::{Time, end_of_wait};
use super::{Arguments, calls};
use crate::descriptors::polling::{self, Again};
use crate::descriptors::{TO_READ, listing, programs as open_files};
use crate::timer::Deadline;
use crate::wait::is_interrupted;
use crate::{log, task, user};
use abi::{EPOLL_CTL_DEL, epoll_event};

pub static LOGS_POLLS: AtomicBool = AtomicBool::new(false);

pub fn look_until<T>(
    end: Option<Deadline>,
    hear: impl Fn(bool) -> Again,
    look: impl FnMut() -> Option<T>,
    report: impl Fn(),
) -> Result<Option<T>, Errno> {
    if LOGS_POLLS.load(Relaxed) {
        log!("[poll] tid {} waits for:", task::id());
        report();
    }
    polling::look_until(end, is_interrupted, hear, look, report).map_err(|_| EINTR)
}

fn poll(a: &Arguments, end: Option<Deadline>) -> Result<usize, Errno> {
    const MOST: usize = 4096;
    const ENTRY: usize = 8;
    let (process, count) = (a.process()?, a.len(1));
    if count > MOST {
        return Err(EINVAL);
    }
    let mut entries = a.output(0, count * ENTRY)?;
    user::read(a.word(0), &mut entries).then_some(()).ok_or(EFAULT)?;
    let entries = RefCell::new(entries);
    let hear = |joins| {
        let entries = entries.borrow();
        let entries = entries.as_chunks::<ENTRY>().0.iter();
        let again = entries.map(|[n0, n1, n2, n3, w0, w1, ..]| {
            let number = c_int::from_le_bytes([*n0, *n1, *n2, *n3]);
            polling::hear(process, number, u16::from_le_bytes([*w0, *w1]).into(), joins)
        });
        again.min().unwrap_or(Again::WhenWoken)
    };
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
    let count_ready = look_until(end, hear, look, report)?.unwrap_or(0);
    entries.into_inner().give(count * ENTRY).ok_or(EFAULT)?;
    Ok(count_ready)
}

fn after_ms(most_ms: i64) -> Option<Deadline> {
    u64::try_from(most_ms).ok().map(Deadline::after_ms)
}

fn end_at(a: &Arguments, at: usize) -> Result<Option<Deadline>, Errno> {
    a.has(at).then(|| end_of_wait(a.read::<Time>(at)?, false, false)).transpose()
}

/// Linux packs these two into 12 bytes.
fn write_event(address: u64, event: &epoll_event) {
    let mut bytes = [0; 12];
    let (events, data) = bytes.split_at_mut(4);
    events.copy_from_slice(&event.events.to_le_bytes());
    data.copy_from_slice(&event.data.to_le_bytes());
    user::write(address, &bytes);
}

fn wait_for_events(a: &Arguments, end: Option<Deadline>) -> Result<usize, Errno> {
    const MOST: usize = 1024;
    const SIZE: usize = 12;
    let most = usize::try_from(a.int(2)).ok().filter(|&most| most > 0).ok_or(EINVAL)?.min(MOST);
    a.can_fill(1, most * SIZE)?;
    if !open_files::is_epoll(a.int(0)).ok_or(EBADF)? {
        return Err(EINVAL);
    }
    let process = a.process()?;
    let mut events = Vec::new();
    events.try_reserve_exact(most).map_err(|_| ENOMEM)?;
    events.resize(most, epoll_event { events: 0, data: 0 });
    let look = || Some(open_files::epoll_events(a.int(0), &mut events)).filter(|&count| count != 0);
    let hear = |joins| polling::hear(process, a.int(0), TO_READ, joins);
    let found = look_until(end, hear, look, || listing::report_one(a.int(0)))?.unwrap_or(0);
    let count = usize::try_from(found).map_err(|_| EBADF)?;
    for (address, event) in (a.word(1)..).step_by(SIZE).zip(&events[..count]) {
        write_event(address, event);
    }
    Ok(count)
}

fn change_epoll(a: &Arguments) -> Result<c_int, Errno> {
    let removes = a.int(1).cast_unsigned() == EPOLL_CTL_DEL;
    let [events, low, high] = if removes { [0; 3] } else { a.read::<[c_int; 3]>(3)? }.map(c_int::cast_unsigned);
    let data = u64::from(high) << 32 | u64::from(low);
    Errno::from_linux(open_files::change_epoll(a.int(0), a.int(1), a.int(2), events, data))
}

fn new_epoll(a: &Arguments) -> Result<c_int, Errno> {
    if a.word(0) & !CLOSE_AT_EXEC != 0 {
        return Err(EINVAL);
    }
    let number = open_files::new_epoll().ok_or(EMFILE)?;
    if a.flag(0, CLOSE_AT_EXEC) {
        open_files::set_ends_at_exec(number, true);
    }
    Ok(number)
}

calls! {
    poll 7 waits |a| => poll(a, after_ms(a.int(2).into()))?;
    sched_yield 24 |_a| => task::give_way();
    epoll_create 213 |a| => { if a.int(0) <= 0 { return Err(EINVAL) }; open_files::new_epoll().ok_or(EMFILE)? };
    epoll_wait 232 waits |a| => wait_for_events(a, after_ms(a.int(3).into()))?;
    epoll_ctl 233 |a| => change_epoll(a)?;
    ppoll 271 waits |a| => with_mask(a, 3, |a| poll(a, end_at(a, 2)?))?;
    epoll_pwait 281 waits |a| => with_mask(a, 4, |a| wait_for_events(a, after_ms(a.int(3).into())))?;
    epoll_create1 291 |a| => new_epoll(a)?;
    epoll_pwait2 441 waits |a| => with_mask(a, 4, |a| wait_for_events(a, end_at(a, 3)?))?;
}
