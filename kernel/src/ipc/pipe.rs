use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::ring::Ring;
use crate::descriptors::{FAILED, Refusal, Step};
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Wait, Waiters};

const MOST: usize = 1024;
const ROOM: usize = 4095;

struct Pipe {
    bytes: Ring<ROOM>,
    read_ends: u32,
    write_ends: u32,
    /// Whoever waits for the other end can miss one that was there only for a moment, but not that it came.
    times_opened: [u32; 2],
    /// A named pipe that nobody has opened for writing yet is not at its end.
    had_writer: bool,
    is_named: bool,
    readers: Waiters,
    writers: Waiters,
}

static ALL: Lock<Vec<Option<Pipe>>> = Lock::new(Vec::new());

impl Pipe {
    fn is_at_end(&self) -> bool {
        self.write_ends == 0 && self.had_writer
    }

    fn close_end(&mut self, is_write_end: bool) {
        let (ends, waiting) = if is_write_end {
            (&mut self.write_ends, &mut self.readers)
        } else {
            (&mut self.read_ends, &mut self.writers)
        };
        *ends = ends.saturating_sub(1);
        if *ends == 0 {
            waiting.wake();
        }
    }
}

fn with<T>(index: usize, or: T, work: impl FnOnce(&mut Pipe) -> T) -> T {
    ALL.lock().get_mut(index).and_then(Option::as_mut).map_or(or, work)
}

pub fn new(is_named: bool) -> Option<usize> {
    let mut all = ALL.lock();
    let slot = all.iter().position(Option::is_none).unwrap_or(all.len());
    if slot == all.len() {
        (slot < MOST && all.try_reserve(1).is_ok()).then(|| all.push(None))?;
    }
    let ends = u32::from(!is_named);
    all[slot] = Some(Pipe {
        bytes: Ring::new(),
        read_ends: ends,
        write_ends: ends,
        times_opened: [0; 2],
        had_writer: !is_named,
        is_named,
        readers: Waiters::new(),
        writers: Waiters::new(),
    });
    Some(slot)
}

pub fn open_end(index: usize, is_write_end: bool) {
    with(index, (), |pipe| {
        let times = &mut pipe.times_opened[usize::from(is_write_end)];
        *times = times.wrapping_add(1);
        if is_write_end {
            pipe.write_ends += 1;
            pipe.had_writer = true;
        } else {
            pipe.read_ends += 1;
        }
    });
}

/// What nobody read is gone when a named pipe of a Linux program is opened anew.
pub fn start_anew(index: usize) {
    with(index, (), |pipe| {
        if pipe.read_ends == 0 && pipe.write_ends == 0 {
            (pipe.bytes, pipe.had_writer) = (Ring::new(), false);
        }
    });
}

pub fn free_if_unused(index: usize) -> bool {
    let mut all = ALL.lock();
    let Some(slot) = all.get_mut(index) else { return false };
    let is_unused = slot.as_ref().is_none_or(|pipe| pipe.read_ends == 0 && pipe.write_ends == 0);
    if is_unused {
        *slot = None;
    }
    is_unused
}

pub fn count(index: usize, write_ends: bool) -> u32 {
    with(index, 0, |pipe| if write_ends { pipe.write_ends } else { pipe.read_ends })
}

pub fn times_opened(index: usize, as_write_end: bool) -> u32 {
    with(index, 0, |pipe| pipe.times_opened[usize::from(as_write_end)])
}

pub fn close_end(index: usize, is_write_end: bool) {
    let mut all = ALL.lock();
    let Some(slot) = all.get_mut(index) else { return };
    let Some(pipe) = slot else { return };
    pipe.close_end(is_write_end);
    if pipe.read_ends == 0 && pipe.write_ends == 0 && !pipe.is_named {
        *slot = None;
    }
}

pub fn forget(task: *mut Task) {
    for pipe in ALL.lock().iter_mut().flatten() {
        pipe.readers.forget(task);
        pipe.writers.forget(task);
    }
}

pub fn read(index: usize, out: &mut [u8], wait: Wait) -> Step {
    with(index, FAILED, |pipe| {
        pipe.readers.leave();
        if !pipe.bytes.is_empty() {
            let len = pipe.bytes.take(out);
            pipe.writers.wake();
            return Step::Done(Ok(len));
        }
        if pipe.is_at_end() {
            return Step::Done(Ok(0));
        }
        pipe.readers.join_if(wait);
        Step::Blocked { moved: 0 }
    })
}

pub fn write(index: usize, bytes: &[u8], wait: Wait) -> Step {
    with(index, FAILED, |pipe| {
        pipe.writers.leave();
        if bytes.is_empty() {
            return Step::Done(Ok(0));
        }
        if pipe.read_ends == 0 {
            return Step::Done(Err(Refusal::PeerIsGone));
        }
        let moved = pipe.bytes.put(bytes);
        if moved > 0 {
            pipe.readers.wake();
        }
        if moved == bytes.len() {
            return Step::Done(Ok(moved));
        }
        pipe.writers.join_if(wait);
        Step::Blocked { moved }
    })
}

pub fn move_bytes(from: usize, to: usize, most: usize, removes: bool) -> Option<usize> {
    let mut all = ALL.lock();
    let [Some(from), Some(to)] = all.get_disjoint_mut([from, to]).ok()? else { return None };
    let len = from.bytes.copy_to(&mut to.bytes, most);
    if len > 0 {
        to.readers.wake();
        if removes {
            from.bytes.skip(len);
            from.writers.wake();
        }
    }
    Some(len)
}

pub fn can_read(index: usize) -> bool {
    with(index, false, |pipe| !pipe.bytes.is_empty() || pipe.is_at_end())
}

pub fn can_write(index: usize) -> bool {
    with(index, false, |pipe| pipe.read_ends == 0 || pipe.bytes.room() > 0)
}

pub fn unread(index: usize) -> Option<usize> {
    with(index, None, |pipe| Some(pipe.bytes.len()))
}

pub fn print(index: usize, out: &mut dyn Write) -> fmt::Result {
    let Some((readers, writers, queued, had_writer)) =
        with(index, None, |pipe| Some((pipe.read_ends, pipe.write_ends, pipe.bytes.len(), pipe.had_writer)))
    else {
        return write!(out, "pipe {index} (gone)");
    };
    write!(out, "pipe {index} readers={readers} writers={writers} queued={queued} had_writer={had_writer}")
}
