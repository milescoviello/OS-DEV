//! The task owns its copies of program memory, because one that is ended while it waits never drops anything.

use core::mem::replace;
use core::ops::{Deref, DerefMut};
use core::ptr::null_mut;

use super::{is_range_ready, prepare_write, read, write};
use crate::memory::heap;
use crate::processes::Process;
use crate::task;

const PART: usize = 64 << 10;

pub struct NotMapped;

#[repr(C, align(16))]
#[derive(Debug)]
pub struct Copy {
    next: *mut Self,
    room: usize,
    len: usize,
}

struct Held(*mut Copy);

impl Held {
    fn new(len: usize) -> Option<Self> {
        // SAFETY: the running task stays allocated.
        let task = unsafe { task::current().as_mut() }?;
        // SAFETY: the task keeps the block for its next call.
        let kept = unsafe { task.kept_copy.as_ref() }.is_some_and(|kept| kept.room >= len);
        let copy = if kept { replace(&mut task.kept_copy, null_mut()) } else { new_block(len)? };
        // SAFETY: the block has room for `len` bytes, and nobody else uses it.
        unsafe { ((*copy).next, (*copy).len) = (task.copies, len) };
        task.copies = copy;
        Some(Self(copy))
    }
}

fn new_block(room: usize) -> Option<*mut Copy> {
    let copy = heap::allocate(room.checked_add(size_of::<Copy>())?).cast::<Copy>();
    if copy.is_null() {
        return None;
    }
    // SAFETY: the block has room for the head and `room` bytes, and nobody else knows it.
    unsafe {
        copy.write(Copy { next: null_mut(), room, len: 0 });
        copy.add(1).cast::<u8>().write_bytes(0, room);
    }
    Some(copy)
}

impl Deref for Held {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // SAFETY: `new` made room for these bytes behind the head and filled them.
        unsafe { core::slice::from_raw_parts(self.0.add(1).cast(), (*self.0).len) }
    }
}

impl DerefMut for Held {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `deref`.
        unsafe { core::slice::from_raw_parts_mut(self.0.add(1).cast(), (*self.0).len) }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: this copy is on the list of the running task, which nobody else changes.
        unsafe {
            let task = &mut *task::current();
            let mut link = &raw mut task.copies;
            while *link != self.0 {
                link = &raw mut (**link).next;
            }
            *link = replace(&mut (*self.0).next, null_mut());
            let is_better = task.kept_copy.as_ref().is_none_or(|kept| kept.room < (*self.0).room);
            let useless =
                if is_better && (*self.0).room <= PART { replace(&mut task.kept_copy, self.0) } else { self.0 };
            free_all(useless);
        }
    }
}

/// # Safety
/// Nobody uses the copies on this list any more.
pub unsafe fn free_all(mut copies: *mut Copy) {
    while !copies.is_null() {
        // SAFETY: each copy on the list is allocated, and nobody else uses it any more.
        unsafe {
            let next = (*copies).next;
            heap::free(copies.cast());
            copies = next;
        }
    }
}

pub struct Input(Held);

impl Deref for Input {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

pub fn input(start: u64, len: usize) -> Option<Input> {
    (len <= PART || is_range_ready(start, len as u64)).then_some(())?;
    let mut copy = Held::new(len)?;
    read(start, &mut copy).then_some(Input(copy))
}

#[must_use]
pub struct Output {
    copy: Held,
    start: u64,
}

impl Deref for Output {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.copy
    }
}

impl DerefMut for Output {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.copy
    }
}

impl Output {
    pub fn give_all(self) -> Option<()> {
        let len = self.len();
        self.give(len)
    }

    pub fn give(self, len: usize) -> Option<()> {
        write(self.start, &self.copy[..len.min(self.copy.len())]).then_some(())
    }
}

fn room(start: u64, len: usize) -> Option<Output> {
    prepare_write(start, len as u64).then_some(())?;
    Some(Output { copy: Held::new(len)?, start })
}

pub fn output(start: u64, len: usize) -> Option<Output> {
    let mut out = room(start, len)?;
    out.fill(0);
    Some(out)
}

fn in_parts<E>(len: usize, mut run: impl FnMut(usize, usize) -> Result<usize, E>) -> Result<usize, E> {
    let mut done = 0;
    loop {
        let part = (len - done).min(PART);
        let moved = match run(done, part) {
            Ok(moved) => moved,
            Err(error) if done == 0 => return Err(error),
            Err(_) => return Ok(done),
        };
        done += moved;
        if moved < part || done == len || Process::current().is_some_and(Process::is_killed) {
            return Ok(done);
        }
    }
}

pub fn take_in_parts<E: From<NotMapped>>(
    start: u64,
    len: usize,
    mut take: impl FnMut(&[u8], usize) -> Result<usize, E>,
) -> Result<usize, E> {
    if !is_range_ready(start, len as u64) {
        return Err(NotMapped.into());
    }
    in_parts(len, |done, part| take(&input(start + done as u64, part).ok_or(NotMapped)?, done))
}

pub fn fill_in_parts<E: From<NotMapped>>(
    start: u64,
    len: usize,
    mut fill: impl FnMut(&mut [u8], usize) -> Result<usize, E>,
) -> Result<usize, E> {
    if !prepare_write(start, len as u64) {
        return Err(NotMapped.into());
    }
    in_parts(len, |done, part| {
        let mut out = room(start + done as u64, part).ok_or(NotMapped)?;
        let moved = fill(&mut out, done)?;
        out.give(moved).ok_or(NotMapped)?;
        Ok(moved)
    })
}
