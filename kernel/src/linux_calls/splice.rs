use alloc::vec::Vec;
use core::ffi::c_int;

use super::descriptors::{length, read_parts, write_at, write_parts, write_some};
use super::errors::*;
use super::{Arguments, calls};
use crate::descriptors::programs::{self as open_files, Sort, pipe_index};
use crate::descriptors::transfer::read_part;
use crate::ipc::pipe;
use crate::lock::with_interrupts;
use crate::task;
use crate::wait::is_interrupted;

const DOES_NOT_WAIT: u64 = 2;
const PART: usize = 64 * 1024;

fn wait_until(is_ready: impl Fn() -> bool, waits: bool) -> Result<(), Errno> {
    const LOOK_AGAIN_MS: u64 = 1;
    while !is_ready() {
        if !waits {
            return Err(EAGAIN);
        }
        if is_interrupted() {
            return Err(EINTR);
        }
        with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
    }
    Ok(())
}

fn buffer(len: usize) -> Result<Vec<u8>, Errno> {
    let mut part = Vec::new();
    part.try_reserve_exact(len.min(PART)).map_err(|_| ENOMEM)?;
    part.resize(len.min(PART), 0);
    Ok(part)
}

fn out_of_pipe(from: usize, to: c_int, start: Option<i64>, len: usize, waits: bool) -> Result<usize, Errno> {
    wait_until(|| pipe::can_read(from), waits)?;
    let mut part = buffer(len)?;
    let found = pipe::look(from, &mut part);
    let data = &part[..found];
    let written = match start {
        _ if data.is_empty() => 0,
        Some(start) => write_at(to, data, start)?,
        None => write_some(to, data, waits)?,
    };
    pipe::skip(from, written);
    Ok(written)
}

fn into_pipe(from: c_int, start: Option<i64>, to: c_int, len: usize, waits: bool) -> Result<usize, Errno> {
    let index = pipe_index(to, true).ok_or(EINVAL)?;
    wait_until(|| pipe::can_write(index), waits)?;
    let mut part = buffer(len.min(pipe::room(index).max(1)))?;
    let found = match start {
        Some(start) => open_files::read_at(from, &mut part, start).ok_or(EINVAL)?,
        None => read_part(from, &mut part, waits)?,
    };
    if found == 0 { Ok(0) } else { write_some(to, &part[..found], true) }
}

/// Before anything waits: the pipe can be empty for good, and the other end the wrong one all along.
fn check_end(number: c_int, is_pipe: bool, writes: bool) -> Result<(), Errno> {
    match open_files::sort(number).ok_or(EBADF)? {
        _ if is_pipe => Ok(()),
        _ if open_files::is_only_a_place(number) => Err(EBADF),
        Sort::Memory | Sort::Socket(_) => Ok(()),
        Sort::File => {
            let access = open_files::access(number).ok_or(EBADF)?;
            let is_allowed = if writes { access.may_write } else { access.may_read };
            if is_allowed && !open_files::is_directory(number) { Ok(()) } else { Err(EBADF) }
        }
        _ => Err(EINVAL),
    }
}

fn splice(a: &Arguments) -> Result<usize, Errno> {
    let (from, to, len) = (a.int(0), a.int(2), length(a, 4)?);
    let waits = !a.flag(5, DOES_NOT_WAIT);
    let pipes = [pipe_index(from, false), pipe_index(to, true)];
    if pipes[0].is_some() && a.has(1) || pipes[1].is_some() && a.has(3) {
        return Err(ESPIPE);
    }
    if pipes == [None; 2] {
        return Err(EINVAL);
    }
    check_end(from, pipes[0].is_some(), false)?;
    check_end(to, pipes[1].is_some(), true)?;
    if len == 0 {
        return Ok(0);
    }
    let start = |at: usize| if a.has(at) { a.read::<i64>(at).map(Some) } else { Ok(None) };
    let starts = [start(1)?, start(3)?];
    let moved = match pipes {
        [Some(from), _] => out_of_pipe(from, to, starts[1], len, waits)?,
        [None, Some(_)] => into_pipe(from, starts[0], to, len, waits)?,
        [None, None] => return Err(EINVAL),
    };
    for (at, start) in [1, 3].into_iter().zip(starts) {
        if let Some(start) = start {
            a.write(at, start.saturating_add(moved as i64))?;
        }
    }
    Ok(moved)
}

fn copy_pipe(a: &Arguments) -> Result<usize, Errno> {
    let ends = pipe_index(a.int(0), false).zip(pipe_index(a.int(1), true));
    let (from, to) = ends.filter(|(from, to)| from != to).ok_or(EINVAL)?;
    wait_until(|| pipe::can_read(from) && pipe::can_write(to), !a.flag(3, DOES_NOT_WAIT))?;
    open_files::move_between_pipes(a.int(0), a.int(1), a.word(2), false).ok_or(EINVAL)
}

fn splice_memory(a: &Arguments) -> Result<usize, Errno> {
    if pipe_index(a.int(0), true).is_some() {
        return write_parts(a, None);
    }
    pipe_index(a.int(0), false).ok_or(EBADF)?;
    read_parts(a, None)
}

calls! {
    splice 275 |a| => splice(a)?;
    tee 276 |a| => copy_pipe(a)?;
    vmsplice 278 |a| => splice_memory(a)?;
}
