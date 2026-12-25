use core::ffi::{c_int, c_long, c_ulong, c_void};

use capi::export;
use capi::memory::slice;

use super::ring::Ring;
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Waiters, wait};

const PIPES: usize = 32;
const ROOM: usize = 4095;
const TRY_AGAIN: c_long = -11;

struct Pipe {
    bytes: Ring<ROOM>,
    read_ends: u32,
    write_ends: u32,
    /// A named pipe that nobody has opened for writing yet is not at its end.
    had_writer: bool,
    is_named: bool,
    readers: Waiters,
    writers: Waiters,
}

static ALL: Lock<[Option<Pipe>; PIPES]> = Lock::new([const { None }; PIPES]);

impl Pipe {
    fn is_at_end(&self) -> bool {
        self.write_ends == 0 && self.had_writer
    }

    fn put(&mut self, bytes: &[u8]) -> usize {
        let len = self.bytes.put(bytes);
        if len > 0 {
            self.readers.wake();
        }
        len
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

fn close(index: c_int, is_write_end: bool) {
    let mut all = ALL.lock();
    let Some(slot) = usize::try_from(index).ok().and_then(|index| all.get_mut(index)) else { return };
    let Some(pipe) = slot else { return };
    pipe.close_end(is_write_end);
    if pipe.read_ends == 0 && pipe.write_ends == 0 && !pipe.is_named {
        *slot = None;
    }
}

pub fn new(is_named: bool) -> Option<usize> {
    let mut all = ALL.lock();
    let slot = all.iter().position(Option::is_none)?;
    let ends = u32::from(!is_named);
    all[slot] = Some(Pipe {
        bytes: Ring::new(),
        read_ends: ends,
        write_ends: ends,
        had_writer: !is_named,
        is_named,
        readers: Waiters::new(),
        writers: Waiters::new(),
    });
    Some(slot)
}

pub fn forget(task: *mut Task) {
    for pipe in ALL.lock().iter_mut().flatten() {
        pipe.readers.forget(task);
        pipe.writers.forget(task);
    }
}

fn with<T>(index: c_int, or: T, work: impl FnOnce(&mut Pipe) -> T) -> T {
    let index = usize::try_from(index).unwrap_or(PIPES);
    ALL.lock().get_mut(index).and_then(Option::as_mut).map_or(or, work)
}

unsafe fn read(index: usize, out: *mut u8, most: usize) -> c_long {
    wait(&ALL, |all| {
        let Some(pipe) = all.get_mut(index).and_then(Option::as_mut) else { return Some(-1) };
        pipe.readers.leave();
        if !pipe.bytes.is_empty() {
            // SAFETY: passed on to the caller.
            let len = unsafe { pipe.bytes.take(out, most) };
            pipe.writers.wake();
            return Some(len as c_long);
        }
        if pipe.is_at_end() {
            return Some(0);
        }
        pipe.readers.join();
        None
    })
}

fn write(index: usize, bytes: &[u8], waits: bool) -> c_long {
    let mut done = 0;
    wait(&ALL, |all| {
        let or = |error| if done > 0 { done as c_long } else { error };
        let Some(pipe) = all.get_mut(index).and_then(Option::as_mut) else { return Some(or(-1)) };
        pipe.writers.leave();
        if done < bytes.len() {
            if pipe.read_ends == 0 {
                return Some(or(-1));
            }
            done += pipe.put(&bytes[done..]);
        }
        if done == bytes.len() {
            return Some(done as c_long);
        }
        if !waits {
            return Some(if done > 0 { done as c_long } else { TRY_AGAIN });
        }
        pipe.writers.join();
        None
    })
}

fn move_bytes(from: c_int, to: c_int, most: usize, removes: bool) -> Option<usize> {
    let mut all = ALL.lock();
    let [Some(from), Some(to)] = all.get_disjoint_mut([usize::try_from(from).ok()?, usize::try_from(to).ok()?]).ok()?
    else {
        return None;
    };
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

fn count(result: Option<usize>) -> c_long {
    result.map_or(-1, |len| len as c_long)
}

export! {
    fn pipe_new() -> c_int { new(false).map_or(-1, |index| index as c_int) }
    fn pipe_readable(index: c_int) -> c_int { with(index, false, |pipe| !pipe.bytes.is_empty() || pipe.is_at_end()).into() }
    fn pipe_writable(index: c_int) -> c_int { with(index, false, |pipe| pipe.read_ends == 0 || pipe.bytes.room() > 0).into() }
    fn pipe_splice(from: c_int, to: c_int, most: c_ulong) -> c_long { count(move_bytes(from, to, most as usize, true)) }
    fn pipe_tee(from: c_int, to: c_int, most: c_ulong) -> c_long { count(move_bytes(from, to, most as usize, false)) }
    fn pipe_open_end(index: c_int, is_write_end: c_int) {
        with(index, (), |pipe| {
            if is_write_end != 0 {
                pipe.write_ends += 1;
                pipe.had_writer = true;
            } else {
                pipe.read_ends += 1;
            }
        });
    }
    fn pipe_close_end(index: c_int, is_write_end: c_int) { close(index, is_write_end != 0) }
}

export! {
    unsafe fn pipe_read(index: c_int, out: *mut c_void, most: c_ulong) -> c_long {
        read(usize::try_from(index).unwrap_or(PIPES), out.cast(), most as usize)
    }
    unsafe fn pipe_write(index: c_int, bytes: *const c_void, len: c_ulong) -> c_long {
        write(usize::try_from(index).unwrap_or(PIPES), slice(bytes.cast(), len as usize), true)
    }
    unsafe fn pipe_write_ex(index: c_int, bytes: *const c_void, len: c_ulong, does_not_wait: c_int) -> c_long {
        write(usize::try_from(index).unwrap_or(PIPES), slice(bytes.cast(), len as usize), does_not_wait == 0)
    }
    unsafe fn pipe_state(
        index: c_int, read_ends: *mut c_int, write_ends: *mut c_int, queued: *mut c_int, had_writer: *mut c_int,
    ) {
        let state = with(index, [-1; 4], |pipe| {
            [pipe.read_ends as c_int, pipe.write_ends as c_int, pipe.bytes.len() as c_int, pipe.had_writer.into()]
        });
        for (out, value) in [read_ends, write_ends, queued, had_writer].into_iter().zip(state) {
            if let Some(out) = out.as_mut() {
                *out = value;
            }
        }
    }
}
