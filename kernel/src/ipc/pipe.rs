use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::ring::Ring;
use crate::descriptors::{FAILED, Refusal, Step};
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Wait, Waiters};

const MOST: usize = 1024;
/// Programs count on this much before anyone reads: a shell writes a whole document into a pipe that it reads later.
const USUAL_ROOM: usize = 64 * 1024;
const MOST_ROOM: usize = 1 << 20;
const WHOLE: usize = 4096;

struct Pipe {
    bytes: Ring<MOST_ROOM>,
    size: usize,
    packets: Option<VecDeque<u16>>,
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
    /// Each packet takes a whole page on Linux, however short it is.
    fn room(&self) -> usize {
        let used = self.packets.as_ref().map_or(self.bytes.len(), |packets| packets.len() * WHOLE);
        self.size.saturating_sub(used)
    }

    fn take(&mut self, out: &mut [u8]) -> usize {
        let Some(len) = self.packets.as_mut().and_then(VecDeque::pop_front) else { return self.bytes.take(out) };
        let len = usize::from(len);
        let room = len.min(out.len());
        let taken = self.bytes.take(&mut out[..room]);
        self.bytes.skip(len - taken);
        taken
    }

    fn put(&mut self, bytes: &[u8]) -> usize {
        let len = self.bytes.put(bytes);
        self.note_put(len);
        len
    }

    fn note_put(&mut self, len: usize) {
        if let Some(packets) = &mut self.packets {
            packets.extend((0..len).step_by(WHOLE).map(|start| (len - start).min(WHOLE) as u16));
        }
    }

    fn skip(&mut self, len: usize) {
        self.bytes.skip(len);
        let mut left = len;
        while let Some(first) = self.packets.as_mut().filter(|_| left > 0).and_then(VecDeque::front_mut) {
            let part = usize::from(*first).min(left);
            (*first, left) = (*first - part as u16, left - part);
            if *first == 0 {
                self.packets.as_mut().map(VecDeque::pop_front);
            }
        }
    }

    fn has_places_for(&mut self, size: usize) -> bool {
        let Some(packets) = &mut self.packets else { return true };
        let count = size / WHOLE;
        packets.len() <= count && packets.try_reserve_exact(count - packets.len()).is_ok()
    }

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
        size: USUAL_ROOM,
        packets: None,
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

pub fn keep_packets_apart(index: usize, wants: bool) -> Option<()> {
    with(index, None, |pipe| {
        if wants == pipe.packets.is_some() {
            return Some(());
        }
        pipe.packets = wants.then(VecDeque::new);
        pipe.has_places_for(pipe.size).then_some(())?;
        pipe.note_put(pipe.bytes.len());
        Some(())
    })
}

pub fn keeps_packets_apart(index: usize) -> bool {
    with(index, false, |pipe| pipe.packets.is_some())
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

pub fn hear(index: usize, is_write_end: bool, joins: bool) {
    with(index, (), |pipe| if is_write_end { &mut pipe.writers } else { &mut pipe.readers }.hear(joins));
}

pub fn times_changed(index: usize, is_write_end: bool) -> u32 {
    with(index, 0, |pipe| if is_write_end { &pipe.writers } else { &pipe.readers }.times_woken())
}

pub fn read(index: usize, out: &mut [u8], wait: Wait) -> Step {
    with(index, FAILED, |pipe| {
        pipe.readers.leave();
        if !pipe.bytes.is_empty() {
            let len = pipe.take(out);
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
        let room = pipe.room();
        let has_to_wait = bytes.len() <= WHOLE && room < bytes.len();
        let moved = if has_to_wait { 0 } else { pipe.put(&bytes[..bytes.len().min(room)]) };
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
    let room = to.room();
    let len = from.bytes.copy_to(&mut to.bytes, most.min(room));
    to.note_put(len);
    if len > 0 {
        to.readers.wake();
        if removes {
            from.skip(len);
            from.writers.wake();
        }
    }
    Some(len)
}

pub fn look(index: usize, out: &mut [u8]) -> usize {
    with(index, 0, |pipe| pipe.bytes.look(out))
}

pub fn skip(index: usize, len: usize) {
    with(index, (), |pipe| {
        pipe.skip(len.min(pipe.bytes.len()));
        pipe.writers.wake();
    });
}

pub fn room(index: usize) -> usize {
    with(index, 0, |pipe| pipe.room())
}

pub fn can_read(index: usize) -> bool {
    with(index, false, |pipe| !pipe.bytes.is_empty() || pipe.is_at_end())
}

pub fn can_write(index: usize) -> bool {
    with(index, false, |pipe| pipe.read_ends == 0 || pipe.room() >= WHOLE)
}

pub fn size(index: usize) -> usize {
    with(index, 0, |pipe| pipe.size)
}

pub enum NotResized {
    TooLarge,
    HoldsMore,
}

pub fn resize(index: usize, wanted: usize) -> Result<usize, NotResized> {
    let size = wanted.max(WHOLE).checked_next_power_of_two().filter(|&size| size <= MOST_ROOM);
    let size = size.ok_or(NotResized::TooLarge)?;
    with(index, Err(NotResized::HoldsMore), |pipe| {
        if pipe.bytes.len() > size || !pipe.has_places_for(size) {
            return Err(NotResized::HoldsMore);
        }
        pipe.size = size;
        pipe.writers.wake();
        Ok(size)
    })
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
