use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};

use alloc::vec::Vec;

use super::{NAME, Name};
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Waiters, wait, wait_until_signal};

const QUEUES: usize = 16;
const MOST_MESSAGES: usize = 16;
const LONGEST_MESSAGE: usize = 128;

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

pub fn open(name: &[u8], most: c_int, longest: c_int) -> Option<usize> {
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

pub fn unlink(name: &[u8]) -> Option<()> {
    let name = Name::cut(name)?;
    let mut all = ALL.lock();
    let mut queue = all.iter_mut().find(|slot| slot.as_ref().is_some_and(|slot| slot.name == name))?.take()?;
    queue.senders.wake();
    queue.receivers.wake();
    Some(())
}

pub fn send(index: c_int, bytes: &[u8], priority: u32) -> c_long {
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

pub fn receive(index: c_int, out: &mut [u8]) -> Option<(usize, u32)> {
    let index = usize::try_from(index).unwrap_or(QUEUES);
    wait_until_signal(&ALL, |all, may_wait| {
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
        let len = bytes.len().min(out.len());
        out[..len].copy_from_slice(&bytes[..len]);
        queue.senders.wake();
        Some(Some((len, priority)))
    })?
}

fn with<T>(index: c_int, work: impl FnOnce(&mut Queue) -> T) -> Option<T> {
    ALL.lock().get_mut(usize::try_from(index).ok()?)?.as_mut().map(work)
}

/// Whether it does not wait, its most messages, the longest one and how many are in it.
pub fn settings(index: c_int) -> Option<[c_long; 4]> {
    with(index, |queue| {
        [queue.does_not_wait.into(), queue.most as c_long, queue.longest as c_long, queue.messages.len() as c_long]
    })
}

pub fn set_waiting(index: c_int, waits: bool) -> Option<()> {
    with(index, |queue| queue.does_not_wait = !waits)
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let all = ALL.lock();
    all.iter().flatten().try_for_each(|queue| writeln!(out, "{}  {}/{}", queue.name, queue.messages.len(), queue.most))
}
