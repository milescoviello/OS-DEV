use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::fmt::{self, Write};

use alloc::vec::Vec;
use capi::export;
use capi::memory::slice;

use super::{NAME, Name, bytes};
use crate::lock::Lock;
use crate::task::Task;
use crate::text::{Text, print_to};
use crate::wait::{Waiters, wait, wait_once};

const QUEUES: usize = 16;
const MOST_MESSAGES: usize = 16;
const LONGEST_MESSAGE: usize = 128;
const LINE: usize = 80;

struct Message {
    priority: u32,
    bytes: Vec<u8>,
}

struct Queue {
    name: Name<NAME>,
    /// In the order they were sent.
    messages: Vec<Message>,
    most: usize,
    longest: usize,
    does_not_wait: bool,
    senders: Waiters,
    receivers: Waiters,
}

static ALL: Lock<[Option<Queue>; QUEUES]> = Lock::new([const { None }; QUEUES]);

pub fn forget(task: *mut Task) {
    for queue in ALL.lock().iter_mut().flatten() {
        queue.senders.forget(task);
        queue.receivers.forget(task);
    }
}

fn limit(asked: c_int, most: usize) -> usize {
    usize::try_from(asked).ok().filter(|asked| (1..=most).contains(asked)).unwrap_or(most)
}

fn open(name: &[u8], most: c_int, longest: c_int) -> Option<usize> {
    let name = Name::cut(name)?;
    let mut all = ALL.lock();
    if let Some(known) = all.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.name == name)) {
        return Some(known);
    }
    let slot = all.iter().position(Option::is_none)?;
    all[slot] = Some(Queue {
        name,
        messages: Vec::new(),
        most: limit(most, MOST_MESSAGES),
        longest: limit(longest, LONGEST_MESSAGE),
        does_not_wait: false,
        senders: Waiters::new(),
        receivers: Waiters::new(),
    });
    Some(slot)
}

fn unlink(name: &[u8]) -> Option<()> {
    let name = Name::cut(name)?;
    let mut all = ALL.lock();
    let mut queue = all.iter_mut().find(|slot| slot.as_ref().is_some_and(|slot| slot.name == name))?.take()?;
    queue.senders.wake();
    queue.receivers.wake();
    Some(())
}

fn send(index: c_int, bytes: &[u8], priority: u32) -> c_long {
    let index = usize::try_from(index).unwrap_or(QUEUES);
    wait(&ALL, |all| {
        let Some(queue) = all.get_mut(index).and_then(Option::as_mut) else { return Some(-1) };
        queue.senders.leave();
        if queue.messages.len() < queue.most {
            let bytes = &bytes[..bytes.len().min(queue.longest)];
            let mut copy = Vec::new();
            if copy.try_reserve_exact(bytes.len()).is_err() || queue.messages.try_reserve(1).is_err() {
                return Some(-1);
            }
            copy.extend_from_slice(bytes);
            queue.messages.push(Message { priority, bytes: copy });
            queue.receivers.wake();
            return Some(bytes.len() as c_long);
        }
        if queue.does_not_wait {
            return Some(-1);
        }
        queue.senders.join();
        None
    })
}

/// # Safety
/// `out` has room for `room` bytes.
unsafe fn receive(index: c_int, out: *mut u8, room: usize) -> Option<(usize, u32)> {
    let index = usize::try_from(index).unwrap_or(QUEUES);
    wait_once(&ALL, |all, may_wait| {
        let Some(queue) = all.get_mut(index).and_then(Option::as_mut) else { return Some(None) };
        queue.receivers.leave();
        let highest = queue.messages.iter().map(|message| message.priority).max();
        let Some(first) = queue.messages.iter().position(|message| Some(message.priority) == highest) else {
            if queue.does_not_wait {
                return Some(None);
            }
            queue.receivers.join_if(may_wait);
            return None;
        };
        let Message { priority, bytes } = queue.messages.remove(first);
        let len = bytes.len().min(room);
        // SAFETY: passed on to the caller.
        unsafe { out.copy_from_nonoverlapping(bytes.as_ptr(), len) };
        queue.senders.wake();
        Some(Some((len, priority)))
    })?
}

fn with(index: c_int, work: impl FnOnce(&mut Queue)) -> c_int {
    let index = usize::try_from(index).unwrap_or(QUEUES);
    let mut all = ALL.lock();
    let queue = all.get_mut(index).and_then(Option::as_mut).map(work);
    if queue.is_some() { 0 } else { -1 }
}

fn print(out: &mut Text) -> fmt::Result {
    for queue in ALL.lock().iter().flatten() {
        if out.has_room_for(LINE) {
            writeln!(out, "{}  {}/{}", queue.name, queue.messages.len(), queue.most)?;
        }
    }
    Ok(())
}

export! {
    unsafe fn mqueue_open(name: *const c_char, most: c_int, longest: c_int) -> c_int {
        open(bytes(name), most, longest).map_or(-1, |index| index as c_int)
    }
    unsafe fn mqueue_unlink(name: *const c_char) -> c_int { if unlink(bytes(name)).is_some() { 0 } else { -1 } }
    unsafe fn mqueue_send(index: c_int, data: *const c_void, len: c_ulong, priority: c_uint) -> c_long {
        send(index, slice(data.cast(), len as usize), priority)
    }
    unsafe fn mqueue_receive(index: c_int, out: *mut c_void, room: c_ulong, priority: *mut c_uint) -> c_long {
        let Some((len, of_message)) = receive(index, out.cast(), room as usize) else { return -1 };
        if let Some(priority) = priority.as_mut() {
            *priority = of_message;
        }
        len as c_long
    }
    unsafe fn mqueue_getattr(
        index: c_int, flags: *mut c_long, most: *mut c_long, longest: *mut c_long, count: *mut c_long,
    ) -> c_int {
        with(index, |queue| {
            let values = [queue.does_not_wait.into(), queue.most as c_long, queue.longest as c_long, queue.messages.len() as c_long];
            for (out, value) in [flags, most, longest, count].into_iter().zip(values) {
                if let Some(out) = out.as_mut() {
                    *out = value;
                }
            }
        })
    }
    unsafe fn mqueue_setattr(index: c_int, flags: c_long, before: *mut c_long) -> c_int {
        with(index, |queue| {
            let old = core::mem::replace(&mut queue.does_not_wait, flags != 0);
            if let Some(before) = before.as_mut() {
                *before = old.into();
            }
        })
    }
    unsafe fn mqueue_format(out: *mut c_char, room: c_int) -> c_int { print_to(out, room, print) }
}
