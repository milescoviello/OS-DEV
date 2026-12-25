use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::{NAME, Name};
use crate::lock::Lock;
use crate::task::{self, Task};
use crate::text::Text;
use crate::wait::{Waiters, wait_until_signal};

const ENTRIES: usize = 8;
const MESSAGES: usize = 15;
const LONGEST_MESSAGE: usize = 128;
const LONGEST_TIMER_MS: u64 = 600_000;

/// Behind a name under `/ipc`, `/event` or `/notify`. Its first use creates it.
pub trait Content: Sized {
    const EMPTY: Self;

    fn write(&mut self, bytes: &[u8]) -> Option<usize>;

    fn read(&mut self, out: &mut [u8]) -> Option<usize>;

    fn pending(&self) -> u64;
}

pub struct Entry<T> {
    name: Name<NAME>,
    content: T,
    waiting: Waiters,
}

pub type Board<T> = Lock<[Option<Entry<T>>; ENTRIES]>;

pub struct Mailbox(VecDeque<Vec<u8>>);
pub struct Counter(u64);
pub struct Flags(u64);

pub static MAILBOXES: Board<Mailbox> = Lock::new([const { None }; ENTRIES]);
pub static COUNTERS: Board<Counter> = Lock::new([const { None }; ENTRIES]);
pub static FLAGS: Board<Flags> = Lock::new([const { None }; ENTRIES]);

fn number(bytes: &[u8]) -> u64 {
    let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit());
    digits.fold(0, |value, digit| value.wrapping_mul(10).wrapping_add(u64::from(digit - b'0')))
}

/// The last byte stays unused, as programs expect.
fn write_number(value: u64, out: &mut [u8]) -> usize {
    let room = out.len().saturating_sub(1);
    out[..room].fill(0);
    let mut text = Text::new(&mut out[..room]);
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

    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        let message = self.0.pop_front()?;
        let len = message.len().min(out.len());
        out[..len].copy_from_slice(&message[..len]);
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

    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        let value = core::mem::take(&mut self.0);
        (value != 0).then(|| write_number(value, out))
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

    fn read(&mut self, out: &mut [u8]) -> Option<usize> {
        let value = core::mem::take(&mut self.0);
        (value != 0).then(|| write_number(value, out))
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

pub fn write<T: Content>(board: &Board<T>, name: &[u8], bytes: &[u8]) -> Option<usize> {
    let mut entries = board.lock();
    let entry = entry(&mut entries, name)?;
    let len = entry.content.write(bytes)?;
    entry.waiting.wake();
    Some(len)
}

/// A signal can end the wait with nothing to read.
pub fn read<T: Content>(board: &Board<T>, name: &[u8], out: &mut [u8]) -> Option<usize> {
    let result = wait_until_signal(board, |entries, may_wait| {
        let Some(entry) = entry(entries, name) else { return Some(None) };
        entry.waiting.leave();
        let len = entry.content.read(out);
        if len.is_none() {
            entry.waiting.join_if(may_wait);
        }
        len.map(Some)
    });
    result.unwrap_or(Some(0))
}

pub fn is_ready<T: Content>(board: &Board<T>, name: &[u8]) -> bool {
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

pub fn print_mailboxes(out: &mut impl Write) -> fmt::Result {
    print(&MAILBOXES, out, "QUEUE                 PENDING", "no mailboxes — write to /ipc/<name> to create one")
}

pub fn print_counters(out: &mut impl Write) -> fmt::Result {
    print(&COUNTERS, out, "EVENT                 COUNT", "none — write to /event/<name> to create one")
}

pub fn print_flags(out: &mut impl Write) -> fmt::Result {
    print(&FLAGS, out, "OBJECT                PENDING-MASK", "none — write to /notify/<name> to create one")
}

pub fn forget(task: *mut Task) {
    fn from<T>(board: &Board<T>, task: *mut Task) {
        board.lock().iter_mut().flatten().for_each(|entry| entry.waiting.forget(task));
    }
    from(&MAILBOXES, task);
    from(&COUNTERS, task);
    from(&FLAGS, task);
}

pub fn sleep_and_tick(ms: &[u8], out: &mut [u8]) -> Option<usize> {
    const TICK: &[u8] = b"tick\n";
    let out = out.get_mut(..=TICK.len())?;
    let ms = number(ms).min(LONGEST_TIMER_MS);
    crate::cpu::enable_interrupts();
    if ms > 0 {
        task::sleep_ms(ms);
    }
    out[..TICK.len()].copy_from_slice(TICK);
    Some(TICK.len())
}
