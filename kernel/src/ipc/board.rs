use alloc::collections::VecDeque;
use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::{self, Write};

use alloc::vec::Vec;
use capi::export;
use capi::memory::slice;

use super::{NAME, Name, bytes};
use crate::lock::Lock;
use crate::task::{self, Task};
use crate::text::{Text, print_to};
use crate::wait::{Waiters, wait_once};

const ENTRIES: usize = 8;
const MESSAGES: usize = 15;
const LONGEST_MESSAGE: usize = 128;
const LONGEST_TIMER_MS: u64 = 600_000;

/// What a program finds behind a name under `/ipc`, `/event` or `/notify`. Its first use creates it.
trait Content: Sized {
    const EMPTY: Self;

    fn write(&mut self, bytes: &[u8]) -> Option<usize>;

    /// # Safety
    /// `out` has room for `room` bytes.
    unsafe fn read(&mut self, out: *mut u8, room: usize) -> Option<usize>;

    fn pending(&self) -> u64;
}

struct Entry<T> {
    name: Name<NAME>,
    content: T,
    waiting: Waiters,
}

type Board<T> = Lock<[Option<Entry<T>>; ENTRIES]>;

struct Mailbox(VecDeque<Vec<u8>>);
struct Counter(u64);
struct Flags(u64);

static MAILBOXES: Board<Mailbox> = Lock::new([const { None }; ENTRIES]);
static COUNTERS: Board<Counter> = Lock::new([const { None }; ENTRIES]);
static FLAGS: Board<Flags> = Lock::new([const { None }; ENTRIES]);

fn number(bytes: &[u8]) -> u64 {
    let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit());
    digits.fold(0, |value, digit| value.wrapping_mul(10).wrapping_add(u64::from(digit - b'0')))
}

/// # Safety
/// `out` has room for `room` bytes.
unsafe fn write_number(value: u64, out: *mut u8, room: usize) -> usize {
    // SAFETY: passed on to the caller. The last byte stays unused, as programs expect.
    let mut text = Text::new(unsafe { capi::memory::zeroed(out, room - 1) });
    let _ = writeln!(text, "{value}");
    text.len()
}

impl Content for Mailbox {
    const EMPTY: Self = Self(VecDeque::new());

    fn write(&mut self, bytes: &[u8]) -> Option<usize> {
        let bytes = &bytes[..bytes.len().min(LONGEST_MESSAGE)];
        if self.0.len() == MESSAGES {
            return None;
        }
        let mut message = Vec::new();
        message.try_reserve_exact(bytes.len()).ok()?;
        self.0.try_reserve(1).ok()?;
        message.extend_from_slice(bytes);
        self.0.push_back(message);
        Some(bytes.len())
    }

    unsafe fn read(&mut self, out: *mut u8, room: usize) -> Option<usize> {
        let message = self.0.pop_front()?;
        let len = message.len().min(room);
        // SAFETY: passed on to the caller.
        unsafe { out.copy_from_nonoverlapping(message.as_ptr(), len) };
        Some(len)
    }

    fn pending(&self) -> u64 {
        self.0.len() as u64
    }
}

impl Content for Counter {
    const EMPTY: Self = Self(0);

    fn write(&mut self, bytes: &[u8]) -> Option<usize> {
        self.0 = self.0.wrapping_add(number(bytes).max(1));
        Some(bytes.len())
    }

    unsafe fn read(&mut self, out: *mut u8, room: usize) -> Option<usize> {
        let value = core::mem::take(&mut self.0);
        // SAFETY: passed on to the caller.
        (value != 0).then(|| unsafe { write_number(value, out, room) })
    }

    fn pending(&self) -> u64 {
        self.0
    }
}

impl Content for Flags {
    const EMPTY: Self = Self(0);

    fn write(&mut self, bytes: &[u8]) -> Option<usize> {
        self.0 |= number(bytes).max(1);
        Some(bytes.len())
    }

    unsafe fn read(&mut self, out: *mut u8, room: usize) -> Option<usize> {
        let value = core::mem::take(&mut self.0);
        // SAFETY: passed on to the caller.
        (value != 0).then(|| unsafe { write_number(value, out, room) })
    }

    fn pending(&self) -> u64 {
        self.0
    }
}

fn entry<'a, T: Content>(entries: &'a mut [Option<Entry<T>>; ENTRIES], name: &[u8]) -> Option<&'a mut Entry<T>> {
    let name = Name::cut(name)?;
    let known = entries.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.name == name));
    let slot = &mut entries[known.or_else(|| entries.iter().position(Option::is_none))?];
    Some(slot.get_or_insert(Entry { name, content: T::EMPTY, waiting: Waiters::new() }))
}

fn write<T: Content>(board: &Board<T>, name: &[u8], bytes: &[u8]) -> c_long {
    let mut entries = board.lock();
    let Some(entry) = entry(&mut entries, name) else { return -1 };
    let Some(len) = entry.content.write(bytes) else { return -1 };
    entry.waiting.wake();
    len as c_long
}

/// # Safety
/// `out` has room for `room` bytes.
unsafe fn read<T: Content>(board: &Board<T>, name: &[u8], out: *mut u8, room: usize) -> c_long {
    let result = wait_once(board, |entries, may_wait| {
        let Some(entry) = entry(entries, name) else { return Some(-1) };
        entry.waiting.leave();
        // SAFETY: passed on to the caller.
        let len = unsafe { entry.content.read(out, room) };
        if len.is_none() {
            entry.waiting.join_if(may_wait);
        }
        len.map(|len| len as c_long)
    });
    result.unwrap_or(0)
}

fn is_ready<T: Content>(board: &Board<T>, name: &[u8]) -> bool {
    let name = Name::cut(name);
    board.lock().iter().flatten().any(|entry| Some(entry.name) == name && entry.content.pending() != 0)
}

fn print<T: Content>(board: &Board<T>, out: &mut impl Write, heading: &str, when_empty: &str) -> fmt::Result {
    let entries = board.lock();
    writeln!(out, "  {heading}")?;
    for entry in entries.iter().flatten() {
        let padding = 20usize.saturating_sub(entry.name.as_bytes().len());
        writeln!(out, "  {}{:padding$}{}", entry.name, "", entry.content.pending())?;
    }
    if entries.iter().all(Option::is_none) {
        writeln!(out, "  ({when_empty})")?;
    }
    Ok(())
}

pub fn forget(task: *mut Task) {
    fn from<T>(board: &Board<T>, task: *mut Task) {
        board.lock().iter_mut().flatten().for_each(|entry| entry.waiting.forget(task));
    }
    from(&MAILBOXES, task);
    from(&COUNTERS, task);
    from(&FLAGS, task);
}

/// # Safety
/// `out` has room for `room` bytes.
unsafe fn sleep_and_tick(ms: &[u8], out: *mut u8, room: usize) -> c_long {
    const TICK: &[u8] = b"tick\n";
    if room <= TICK.len() {
        return -1;
    }
    let ms = number(ms).min(LONGEST_TIMER_MS);
    crate::cpu::enable_interrupts();
    if ms > 0 {
        task::sleep_ms(ms);
    }
    // SAFETY: the room was checked above.
    unsafe { out.copy_from_nonoverlapping(TICK.as_ptr(), TICK.len()) };
    TICK.len() as c_long
}

export! {
    unsafe fn mbox_write(name: *const c_char, data: *const c_void, len: c_ulong) -> c_long {
        write(&MAILBOXES, bytes(name), slice(data.cast(), len as usize))
    }
    unsafe fn mbox_read(name: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        read(&MAILBOXES, bytes(name), out.cast(), room as usize)
    }
    unsafe fn mbox_ready(name: *const c_char) -> c_int { is_ready(&MAILBOXES, bytes(name)).into() }
    unsafe fn mbox_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| {
            print(&MAILBOXES, out, "QUEUE                 PENDING", "no mailboxes — write to /ipc/<name> to create one")
        })
    }
    unsafe fn eventfd_write(name: *const c_char, data: *const c_void, len: c_ulong) -> c_long {
        write(&COUNTERS, bytes(name), slice(data.cast(), len as usize))
    }
    unsafe fn eventfd_read(name: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        if room < 2 { -1 } else { read(&COUNTERS, bytes(name), out.cast(), room as usize) }
    }
    unsafe fn eventfd_ready(name: *const c_char) -> c_int { is_ready(&COUNTERS, bytes(name)).into() }
    unsafe fn eventfd_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| {
            print(&COUNTERS, out, "EVENT                 COUNT", "none — write to /event/<name> to create one")
        })
    }
    unsafe fn notify_signal(name: *const c_char, data: *const c_void, len: c_ulong) -> c_long {
        write(&FLAGS, bytes(name), slice(data.cast(), len as usize))
    }
    unsafe fn notify_wait(name: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        if room < 2 { -1 } else { read(&FLAGS, bytes(name), out.cast(), room as usize) }
    }
    unsafe fn notify_ready(name: *const c_char) -> c_int { is_ready(&FLAGS, bytes(name)).into() }
    unsafe fn notify_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| {
            print(&FLAGS, out, "OBJECT                PENDING-MASK", "none — write to /notify/<name> to create one")
        })
    }
    unsafe fn timer_read(ms: *const c_char, out: *mut c_void, room: c_ulong) -> c_long {
        sleep_and_tick(bytes(ms), out.cast(), room as usize)
    }
}
