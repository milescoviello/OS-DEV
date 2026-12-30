use core::ffi::c_int;

use super::{Arguments, calls};
use crate::descriptors::polling::{self, Again};
use crate::descriptors::programs as own;
use crate::descriptors::{Refusal, TO_READ, TO_WRITE, code, transfer};
use crate::ipc::file_lock::{self, Owner, Place};
use crate::ipc::{named_pipe, terminal};
use crate::lock::with_interrupts;
use crate::processes::end_if_killed;
use crate::signals::{self, settings::change_mask};
use crate::timer::{Deadline, NS_PER_MS};
use crate::{storage, user, window};
use abi::{O_CLOEXEC, epoll_event, flock};

const POLL_ENTRY: u64 = 8;
const MOST_POLLED: c_int = 64;

fn flush(number: c_int) -> Option<()> {
    own::is_file(number)?;
    storage::flush_all().then_some(())
}

fn write(a: &Arguments) -> Option<i64> {
    let (process, number) = (a.process?, a.int(0));
    if own::leads_elsewhere(process, number) {
        return Some(write_all(a));
    }
    let data = a.input(1, a.len(2))?;
    window::write(process, &data);
    Some(data.len() as i64)
}

fn read(a: &Arguments) -> Option<i64> {
    let (process, number) = (a.process?, a.int(0));
    if own::leads_elsewhere(process, number) {
        return Some(read_all(a));
    }
    a.fill(1, a.len(2), |out| Some(window::read(process, out))).map(|len| len as i64)
}

fn read_all(a: &Arguments) -> i64 {
    code(user::fill_in_parts(a.word(1), a.len(2), |out, done| transfer::read_part(a.int(0), out, done == 0)))
}

fn write_all(a: &Arguments) -> i64 {
    code(user::take_in_parts(a.word(1), a.len(2), |data, _| transfer::write(a.int(0), data)))
}

/// A part that moves only partly ends the call, like one that fails after others were moved.
fn move_parts(a: &Arguments, mut run: impl FnMut(u64, usize, i64) -> i64) -> Option<i64> {
    const MOST_PARTS: c_int = 16;
    const PART: usize = 16;
    let count = Some(a.int(2)).filter(|count| (1..=MOST_PARTS).contains(count))? as usize;
    a.can_take(1, count * PART)?;
    let mut total = 0;
    for address in (a.word(1)..).step_by(PART).take(count) {
        let mut part = [0; 2];
        let [start, len] = if user::read_words(address, &mut part) { part } else { [0, u64::MAX] };
        if len == 0 {
            continue;
        }
        let moved = if user::is_range_ready(start, len) { run(start, len as usize, total) } else { -1 };
        if moved < 0 {
            return (total > 0).then_some(total);
        }
        total += moved;
        if moved.cast_unsigned() < len {
            break;
        }
    }
    Some(total)
}

fn read_part(a: &Arguments, start: u64, len: usize, offset: Option<i64>, waits: bool) -> i64 {
    code(user::fill_in_parts(start, len, |out, done| match offset {
        Some(offset) => own::read_at(a.int(0), out, offset.saturating_add(done as i64)).ok_or(Refusal::Failed),
        None => transfer::read_part(a.int(0), out, waits && done == 0),
    }))
}

fn write_part(a: &Arguments, start: u64, len: usize, offset: Option<i64>) -> i64 {
    code(user::take_in_parts(start, len, |data, done| match offset {
        Some(offset) => own::write_at(a.int(0), data, offset.saturating_add(done as i64)),
        None => transfer::write(a.int(0), data),
    }))
}

fn set_timer(a: &Arguments) -> Option<()> {
    let [first, interval] = [a.signed(1), a.signed(2)].map(|ms| u64::try_from(ms).unwrap_or(0));
    own::set_timer(a.int(0), (first > 0).then(|| Deadline::after_ms(first)), interval.saturating_mul(NS_PER_MS))
}

/// Nothing when a signal ended the wait, and nothing found when the time did.
pub fn look_until<T>(
    most_ms: i64,
    stops_for_signals: bool,
    hear: impl Fn(bool) -> Again,
    look: impl FnMut() -> Option<T>,
) -> Option<Option<T>> {
    let end = u64::try_from(most_ms).ok().map(Deadline::after_ms);
    let is_interrupted = || stops_for_signals && signals::is_any_deliverable();
    polling::look_until(end, is_interrupted, hear, look, || {}).ok()
}

/// Signals that arrive while the program waits with another mask are handled before the old mask is back.
fn with_mask(a: &mut Arguments, mask: u64, run: impl FnOnce(&Arguments) -> Option<Option<i64>>) -> u64 {
    const SET: c_int = 2;
    let before = change_mask(SET, mask);
    end_if_killed();
    let result = match with_interrupts(|| run(a)) {
        Some(found) => found.unwrap_or(0).cast_unsigned(),
        None => {
            a.registers.rax = u64::MAX;
            signals::deliver_pending(a.registers);
            a.registers.rax
        }
    };
    change_mask(SET, before);
    result
}

fn poll(a: &Arguments, stops_for_signals: bool) -> Option<Option<i64>> {
    let process = a.process?;
    let entries = || (a.word(0)..).step_by(POLL_ENTRY as usize).take(a.len(1));
    let asked = |address: u64| {
        let mut entry = [0; POLL_ENTRY as usize];
        user::read(address, &mut entry);
        let [n0, n1, n2, n3, wanted @ .., _, _] = entry;
        (i32::from_le_bytes([n0, n1, n2, n3]), u32::from(u16::from_le_bytes(wanted)))
    };
    let hear = |joins| {
        let again = entries().map(asked).map(|(number, wanted)| polling::hear(process, number, wanted, joins)).min();
        again.unwrap_or(Again::WhenWoken)
    };
    look_until(a.signed(2), stops_for_signals, hear, || {
        let mut count = 0;
        for address in entries() {
            let (number, wanted) = asked(address);
            let ready = own::ready(process, number, wanted);
            user::write(address + 6, &(ready as u16).to_le_bytes());
            count += i64::from(ready != 0);
        }
        (count > 0).then_some(count)
    })
}

fn can_poll(a: &Arguments) -> Option<()> {
    let count = Some(a.int(1)).filter(|count| (1..=MOST_POLLED).contains(count))?;
    user::prepare_write(a.word(0), count as u64 * POLL_ENTRY).then_some(())
}

type Set = [u64; 4];

fn select(a: &Arguments) -> Option<i64> {
    const NOT_OPEN: u32 = 0x20;
    const MOST: c_int = 256;
    let process = a.process?;
    let count = Some(a.int(0)).filter(|count| (0..=MOST).contains(count))?;
    let get = |at: usize| if a.has(at) { a.read::<Set>(at) } else { Some([0; 4]) };
    let (to_read, to_write) = (get(1)?, get(2)?);
    a.write_if_wanted(3, [0u64; 4])?;
    let most_ms = if a.has(4) {
        let [seconds, us] = a.read::<[i64; 2]>(4)?;
        seconds.wrapping_mul(1000).wrapping_add(us / 1000)
    } else {
        -1
    };
    let has = |set: &Set, number: c_int| set[number as usize / 64] >> (number % 64) & 1 != 0;
    let asked = || {
        let wanted_of = |number| {
            let wanted = [(TO_READ, &to_read), (TO_WRITE, &to_write)].into_iter();
            wanted.filter(|(_, set)| has(set, number)).map(|(bit, _)| bit).sum::<u32>()
        };
        (0..count).map(move |number| (number, wanted_of(number))).filter(|&(_, wanted)| wanted != 0)
    };
    let hear = |joins| {
        let again = asked().map(|(number, wanted)| polling::hear(process, number, wanted, joins)).min();
        again.unwrap_or(Again::WhenWoken)
    };
    let look = || {
        let (mut readable, mut writable, mut ready_count) = ([0; 4], [0; 4], 0);
        for (number, wanted) in asked() {
            let ready = own::ready(process, number, wanted);
            if ready == NOT_OPEN {
                return Some(None);
            }
            for (bit, set) in [(TO_READ, &mut readable), (TO_WRITE, &mut writable)] {
                if wanted & ready & bit != 0 {
                    set[number as usize / 64] |= 1 << (number % 64);
                    ready_count += 1;
                }
            }
        }
        (ready_count > 0).then_some(Some((readable, writable, ready_count)))
    };
    let (readable, writable, ready_count) =
        look_until(most_ms, false, hear, look)?.unwrap_or(Some(([0; 4], [0; 4], 0)))?;
    a.write_if_wanted(1, readable)?;
    a.write_if_wanted(2, writable)?;
    Some(ready_count)
}

fn wait_for_events(a: &Arguments, stops_for_signals: bool) -> Option<Option<i64>> {
    let mut events = [epoll_event { events: 0, data: 0 }; MOST_POLLED as usize];
    let events = &mut events[..a.len(2)];
    let process = a.process?;
    let hear = |joins| polling::hear(process, a.int(0), TO_READ, joins);
    look_until(a.signed(3), stops_for_signals, hear, || {
        let count = own::epoll_events(a.int(0), events);
        let taken = events.iter().take(count.max(0) as usize).enumerate();
        for (index, event) in taken {
            let words = [event.events.into(), event.data];
            user::write_words(a.word(1) + index as u64 * size_of::<epoll_event>() as u64, &words);
        }
        (count != 0).then_some(count.into())
    })
}

fn can_take_events(a: &Arguments) -> Option<()> {
    let most = Some(a.int(2)).filter(|most| (1..=MOST_POLLED).contains(most))?;
    user::prepare_write(a.word(1), most as u64 * size_of::<epoll_event>() as u64).then_some(())
}

fn change_epoll(a: &Arguments) -> Option<c_int> {
    let event = if a.has(3) { a.read::<epoll_event>(3)? } else { epoll_event { events: 0, data: 0 } };
    Some(own::change_epoll(a.int(0), a.int(1), a.int(2), event.events, event.data))
}

fn control(a: &Arguments) -> Option<i64> {
    const GET_LOCK: c_int = 5;
    const SET_LOCK_AND_WAIT: c_int = 7;
    const UNLOCKED: i16 = 2;
    let (number, command) = (a.int(0), a.int(1));
    if !(GET_LOCK..=SET_LOCK_AND_WAIT).contains(&command) {
        return Some(own::control(number, command, a.signed(2))?.into());
    }
    let lock = a.read::<flock>(2)?;
    let (path, owner) = (own::path_of(number)?, Owner::Process(a.process?.id()));
    let place = Place::File(path.bytes());
    let (kind, range) = (lock.l_type.into(), file_lock::Range { start: lock.l_start, len: lock.l_len });
    if command != GET_LOCK {
        let waits = command == SET_LOCK_AND_WAIT;
        return file_lock::lock_range(place, owner, kind, range, waits).ok().map(|()| 0);
    }
    let found = match file_lock::find_conflict(place, owner, kind, range) {
        Some((owner, kind, range)) => {
            let l_pid = if let Owner::Process(id) = owner { id } else { -1 };
            flock { l_type: kind as i16, l_pid, l_start: range.start, l_len: range.len, ..lock }
        }
        None => flock { l_type: UNLOCKED, ..lock },
    };
    a.write(2, found)?;
    Some(0)
}

fn send_file(a: &Arguments) -> Option<i64> {
    let mut offset = if a.has(2) { Some(a.read::<u64>(2)?) } else { None };
    let sent = code(own::send_file(a.int(0), a.int(1), offset.as_mut(), a.len(3))?);
    if let Some(offset) = offset {
        a.write(2, offset)?;
    }
    Some(sent)
}

fn counted(a: &Arguments, is_write: bool, moved: i64) -> i64 {
    if let (Some(process), Ok(len)) = (a.process, u64::try_from(moved)) {
        crate::processes::count_transfer(process, is_write, len);
    }
    moved
}

calls! {
    SYS_write STDIO |a| => write(a)?;
    SYS_read STDIO |a| => read(a)?;
    SYS_fdread STDIO waits |a| => counted(a, false, read_all(a));
    SYS_fdwrite STDIO |a| => counted(a, true, write_all(a));
    SYS_pread STDIO |a| => read_part(a, a.word(1), a.len(2), Some(a.signed(3)), true);
    SYS_pwrite STDIO |a| => write_part(a, a.word(1), a.len(2), Some(a.signed(3)));
    SYS_readv STDIO |a| => move_parts(a, |start, len, done| read_part(a, start, len, None, done == 0))?;
    SYS_writev STDIO |a| => move_parts(a, |start, len, _| write_part(a, start, len, None))?;
    SYS_preadv STDIO |a| => move_parts(a, |start, len, done| read_part(a, start, len, Some(a.signed(3).saturating_add(done)), true))?;
    SYS_pwritev STDIO |a| => move_parts(a, |start, len, done| write_part(a, start, len, Some(a.signed(3).saturating_add(done))))?;
    SYS_fdclose STDIO |a| => own::close_own(a.int(0));
    SYS_dup STDIO |a| => own::control(a.int(0), 0, 0);
    SYS_dup2 STDIO |a| => own::dup2(a.int(0), a.int(1));
    SYS_dup3 NOTHING |a| => own::dup3(a.int(0), a.int(1), a.int(2) as u32 & O_CLOEXEC != 0);
    SYS_close_range NOTHING |a| => own::close_range(a.word(0) as u32, a.word(1) as u32, a.int(2));
    SYS_fcntl NOTHING |a| => control(a)?;
    SYS_open RPATH |a| => own::open(a.path(0)?.as_c(), a.int(1))?;
    SYS_openat RPATH |a| => own::open(super::files::path_at(a, 0, 1)?.as_c(), a.int(2))?;
    SYS_lseek STDIO |a| => own::seek(a.int(0), a.signed(1), a.int(2));
    SYS_ftruncate NOTHING |a| => own::resize(a.int(0), a.signed(1));
    SYS_fsync WPATH |a| => flush(a.int(0));
    SYS_fdatasync WPATH |a| => flush(a.int(0));
    SYS_sync_file_range WPATH |a| => flush(a.int(0));
    SYS_sync WPATH |_a| => { storage::flush_all(); };
    SYS_futimens WPATH |a| => own::set_times_of(a.int(0), a.signed(1), a.signed(2));
    SYS_sendfile NOTHING |a| => send_file(a)?;
    SYS_splice NOTHING |a| => own::move_between_pipes(a.int(0), a.int(1), a.word(2), true);
    SYS_tee NOTHING |a| => own::move_between_pipes(a.int(0), a.int(1), a.word(2), false);
    SYS_pipe STDIO |a| => a.write(0, own::new_pipe(0)?)?;
    SYS_pipe2 STDIO |a| => a.write(0, own::new_pipe(a.int(1))?)?;
    SYS_mkfifo STDIO |a| => named_pipe::make(a.path(0)?.bytes())?;
    SYS_fifo_open STDIO |a| => own::open_named_pipe(a.path(0)?.bytes(), a.int(1) != 0)?;
    SYS_memfd_create NOTHING |a| => own::new_memory_file(&a.text_or_empty(0)?)?;
    SYS_memfd_seal NOTHING |a| => own::seal(a.int(0), a.word(1) as u32).map(i64::from);
    SYS_timerfd_create NOTHING |_a| => own::new_timer();
    SYS_timerfd_settime NOTHING |a| => set_timer(a)?;
    SYS_eventfd STDIO |a| => own::new_event(a.word(0) as u32, a.int(1));
    SYS_inotify_init NOTHING |_a| => own::new_watches();
    SYS_inotify_add_watch NOTHING |a| => own::watch_path(a.int(0), a.path(1)?.bytes(), a.word(2) as u32)?.ok()?;
    SYS_inotify_rm_watch NOTHING |a| => own::stop_watching(a.int(0), a.int(1));
    SYS_pidfd_open NOTHING |a| => own::open_process(a.int(0));
    SYS_pidfd_send_signal NOTHING |a| => own::send_signal(a.int(0), a.int(1));
    SYS_pidfd_getfd STDIO |a| => own::take_from(a.int(0), a.int(1));
    SYS_epoll_create1 NOTHING |_a| => own::new_epoll();
    SYS_epoll_ctl NOTHING |a| => change_epoll(a)?;
    SYS_epoll_wait NOTHING waits |a| => { can_take_events(a)?; wait_for_events(a, false)?.unwrap_or(0) };
    SYS_epoll_pwait NOTHING |a| => { can_take_events(a)?; with_mask(a, a.word(4), |a| wait_for_events(a, true)) };
    SYS_poll NOTHING waits |a| => { can_poll(a)?; poll(a, false)?.unwrap_or(0) };
    SYS_ppoll NOTHING |a| => { can_poll(a)?; with_mask(a, a.word(3), |a| poll(a, true)) };
    SYS_select NOTHING waits |a| => select(a)?;
    SYS_ptsname STDIO |a| => own::terminal_number(a.int(0))?;
    SYS_pty_open STDIO |_a| => terminal::open()?;
    SYS_pty_read STDIO |a| => a.fill(1, a.len(2), |out| own::read_terminal(a.int(0), out))?;
    SYS_pty_write STDIO |a| => terminal::write(a.int(0), &a.input(1, a.len(2))?)?;
    SYS_pty_close STDIO |a| => terminal::close(a.int(0)).then_some(())?;
    SYS_pty_ctl STDIO |a| => terminal::control(a.int(0), a.int(1), a.int(2));
}
