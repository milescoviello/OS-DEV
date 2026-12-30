use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::*;
use super::files::{APPEND, CLOSE_AT_EXEC, DO_NOT_WAIT, READ_AND_WRITE, SIGNALS_CHANGES, WRITE_ONLY};
use super::paths::without_links;
use super::status::Status;
use super::{Arguments, calls};
use crate::descriptors::programs::{self as open_files, Sort, State, set_ends_at_exec, set_waits, sort};
use crate::descriptors::{Refusal, transfer};
use crate::files::{self, Path, watch};
use crate::ipc::file_lock::{self, Owner, Place, READ_RANGE, Range, UNLOCK_RANGE, WRITE_RANGE};
use crate::ipc::pipe::{self, NotResized};
use crate::lock::with_interrupts;
use crate::processes::Process;
use crate::processes::limits::{self, Limit};
use crate::signals::{self, FILE_TOO_LARGE};
use crate::{storage, user};
use abi::{EFD_CLOEXEC, EFD_NONBLOCK, EFD_SEMAPHORE, flock};

const DUPLICATE: c_int = 0;
const DUPLICATE_UNTIL_EXEC: c_int = 1030;
const FROM_HERE: c_int = 1;

impl From<Refusal> for Errno {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Failed => EBADF,
            Refusal::IsFull => ENOSPC,
            Refusal::TryAgain => EAGAIN,
            Refusal::IsDirectory => EISDIR,
            Refusal::PeerIsGone => EPIPE,
            Refusal::IsReset => ECONNRESET,
            Refusal::TimedOut => ETIMEDOUT,
            Refusal::Unreachable => ENETUNREACH,
            Refusal::HungUp => EIO,
            Refusal::Interrupted => EINTR,
            Refusal::StopsFirst => START_AGAIN,
            Refusal::TooLong => EMSGSIZE,
            Refusal::IsTaken => EADDRINUSE,
            Refusal::NotConnected => ENOTCONN,
            Refusal::NobodyThere => ECONNREFUSED,
            Refusal::OtherKind => EPROTOTYPE,
            Refusal::NoDestination => EDESTADDRREQ,
            Refusal::NotPossible => EINVAL,
        }
    }
}

pub fn write(number: c_int, data: &[u8]) -> Result<usize, Errno> {
    write_some(number, data, true)
}

pub fn write_some(number: c_int, data: &[u8], waits: bool) -> Result<usize, Errno> {
    let len = transfer::write_part(number, data, waits)?;
    let is_local = || matches!(sort(number), Some(Sort::Socket(State::Local { .. })));
    if len == 0 && !data.is_empty() && is_local() { Err(EAGAIN) } else { Ok(len) }
}

pub fn length(a: &Arguments, at: usize) -> Result<usize, Errno> {
    usize::try_from(a.signed(at)).map_err(|_| EINVAL)
}

fn read_all(a: &Arguments) -> Result<usize, Errno> {
    let len = length(a, 2)?;
    if len == 0 {
        return sort(a.int(0)).map(|_| 0).ok_or(EBADF);
    }
    user::fill_in_parts(a.word(1), len, |out, done| Ok(transfer::read_part(a.int(0), out, done == 0)?))
}

fn write_all(a: &Arguments) -> Result<usize, Errno> {
    let (number, len) = (a.int(0), length(a, 2)?);
    if len == 0 { write(number, &[]) } else { user::take_in_parts(a.word(1), len, |data, _| write(number, data)) }
}

fn move_parts(a: &Arguments, mut run: impl FnMut(u64, usize, usize) -> Result<usize, Errno>) -> Result<usize, Errno> {
    const MOST_PARTS: usize = 1024;
    let count = length(a, 2).ok().filter(|&count| count <= MOST_PARTS).ok_or(EINVAL)?;
    user::is_range_ready(a.word(1), (count * size_of::<[u64; 2]>()) as u64).then_some(()).ok_or(EFAULT)?;
    let mut total = 0;
    let mut parts = (0..count).map(|index| a.read_nth::<[u64; 2]>(1, index));
    if parts.any(|part| part.is_some_and(|[_, len]| len.cast_signed() < 0)) {
        return Err(EINVAL);
    }
    for index in 0..count {
        let [start, len] = a.read_nth::<[u64; 2]>(1, index).ok_or(EFAULT)?;
        if len == 0 {
            continue;
        }
        match run(start, len as usize, total) {
            Ok(moved) => {
                total += moved;
                if (moved as u64) < len {
                    break;
                }
            }
            Err(error) if total == 0 => return Err(error),
            Err(_) => break,
        }
    }
    Ok(total)
}

/// Room for all parts when there are several small ones: whoever reads the other end must not see only some of them,
/// and a message is not one message for each part.
fn room_for_parts(a: &Arguments) -> Result<Option<Vec<u8>>, Errno> {
    const MOST: usize = 64 << 10;
    let (mut total, mut count) = (0_usize, 0);
    move_parts(a, |_, len, _| {
        (total, count) = (total.saturating_add(len), count + 1);
        Ok(len)
    })?;
    let mut room = Vec::new();
    if count < 2 || total > MOST || room.try_reserve_exact(total).is_err() {
        return Ok(None);
    }
    room.resize(total, 0);
    Ok(Some(room))
}

fn has_messages(number: c_int) -> bool {
    use crate::descriptors::programs::State::{Datagrams, Mailbox, Netlink};
    matches!(sort(number), Some(Sort::Socket(Datagrams { .. } | Mailbox { .. } | Netlink { .. })))
}

pub fn read_parts(a: &Arguments, offset: Option<i64>) -> Result<usize, Errno> {
    let number = a.int(0);
    if has_messages(number)
        && let Some(mut room) = room_for_parts(a)?
    {
        let len = transfer::read_part(number, &mut room, true)?;
        return move_parts(a, |start, len_of_part, before| {
            let part = &room[before..len.min(before.saturating_add(len_of_part))];
            user::write(start, part).then_some(part.len()).ok_or(EFAULT)
        });
    }
    move_parts(a, |start, len, before| {
        user::fill_in_parts(start, len, |out, done| match offset {
            Some(offset) => read_from(number, out, offset.saturating_add((before + done) as i64)),
            None => Ok(transfer::read_part(number, out, before + done == 0)?),
        })
    })
}

pub fn write_parts(a: &Arguments, offset: Option<i64>) -> Result<usize, Errno> {
    let number = a.int(0);
    let write_after = |data: &[u8], before: usize| match offset {
        Some(offset) => write_at(number, data, offset.saturating_add(before as i64)),
        None => write(number, data),
    };
    if let Some(mut room) = room_for_parts(a)? {
        let len = move_parts(a, |start, len, before| {
            // The program can change the list after its lengths were added up.
            let part = room.get_mut(before..before.saturating_add(len)).ok_or(EINVAL)?;
            user::read(start, part).then_some(len).ok_or(EFAULT)
        })?;
        return write_after(&room[..len], 0);
    }
    move_parts(a, |start, len, before| user::take_in_parts(start, len, |data, done| write_after(data, before + done)))
}

fn from_the_start(a: &Arguments) -> Result<i64, Errno> {
    Some(a.signed(3)).filter(|&offset| offset >= 0).ok_or(EINVAL)
}

fn open_process(a: &Arguments) -> Result<c_int, Errno> {
    if a.int(0) <= 0 || a.word(1) as u32 as u64 & !DO_NOT_WAIT != 0 {
        return Err(EINVAL);
    }
    let number = open_files::open_process(a.int(0)).ok_or(ESRCH)?;
    set_waits(number, !a.flag(1, DO_NOT_WAIT));
    Ok(number)
}

fn offset_if_any(a: &Arguments) -> Result<Option<i64>, Errno> {
    const WHERE_THE_FILE_IS: i64 = -1;
    if a.signed(3) == WHERE_THE_FILE_IS { Ok(None) } else { from_the_start(a).map(Some) }
}

fn check_ways(a: &Arguments) -> Result<(), Errno> {
    const HAS_HIGH_PRIORITY: u64 = 1;
    const DOES_NOT_WAIT: u64 = 8;
    if a.word(5) as u32 as u64 & !(HAS_HIGH_PRIORITY | DOES_NOT_WAIT) == 0 { Ok(()) } else { Err(EOPNOTSUPP) }
}

fn read_at(a: &Arguments) -> Result<usize, Errno> {
    let start = from_the_start(a)?;
    user::fill_in_parts(a.word(1), length(a, 2)?, |out, done| {
        read_from(a.int(0), out, start.saturating_add(done as i64))
    })
}

fn read_from(number: c_int, out: &mut [u8], offset: i64) -> Result<usize, Errno> {
    match sort(number).ok_or(EBADF)? {
        Sort::File if open_files::is_directory(number) => Err(EISDIR),
        Sort::File if !open_files::access(number).is_some_and(|access| access.may_read) => Err(EBADF),
        Sort::File => open_files::read_at(number, out, offset).ok_or(EIO),
        Sort::Memory => {
            open_files::read_memory_at(number, out, u64::try_from(offset).map_err(|_| EINVAL)?).ok_or(EBADF)
        }
        _ => Err(ESPIPE),
    }
}

pub fn write_at(number: c_int, data: &[u8], offset: i64) -> Result<usize, Errno> {
    if offset < 0 {
        return Err(EINVAL);
    }
    match sort(number).ok_or(EBADF)? {
        Sort::File => Ok(open_files::write_at(number, data, offset)?),
        Sort::Memory => {
            let offset = u64::try_from(offset).map_err(|_| EINVAL)?;
            open_files::write_memory_at(number, data, offset).map(|()| data.len()).ok_or(EBADF)
        }
        _ => Err(ESPIPE),
    }
}

fn close(a: &Arguments) -> Result<(), Errno> {
    let close = || open_files::close_own(a.int(0)).is_some();
    let is_socket = matches!(sort(a.int(0)), Some(Sort::Socket(_)));
    let is_closed = if is_socket { with_interrupts(close) } else { close() };
    is_closed.then_some(()).ok_or(EBADF)
}

fn duplicate_to(a: &Arguments) -> Result<c_int, Errno> {
    if a.int(0) == a.int(1) || a.word(2) as u32 & !(CLOSE_AT_EXEC as u32) != 0 {
        return Err(EINVAL);
    }
    open_files::dup3(a.int(0), a.int(1), a.flag(2, CLOSE_AT_EXEC)).ok_or(EBADF)
}

fn open_pipe(a: &Arguments, flags: u64) -> Result<(), Errno> {
    if flags & !(DO_NOT_WAIT | CLOSE_AT_EXEC | KEEPS_PACKETS) != 0 {
        return Err(EINVAL);
    }
    a.can_write::<[c_int; 2]>(0)?;
    let ends = open_files::new_pipe((flags & KEEPS_PACKETS) as c_int).ok_or(EMFILE)?;
    for end in ends {
        set_flags(end, flags);
    }
    a.write(0, ends)
}

pub fn set_flags(number: c_int, flags: u64) {
    if flags & DO_NOT_WAIT != 0 {
        set_waits(number, false);
    }
    if flags & CLOSE_AT_EXEC != 0 {
        set_ends_at_exec(number, true);
    }
}

impl From<file_lock::Refusal> for Errno {
    fn from(refusal: file_lock::Refusal) -> Self {
        match refusal {
            file_lock::Refusal::Taken => EAGAIN,
            file_lock::Refusal::NoRoom => ENOLCK,
            file_lock::Refusal::Interrupted => EINTR,
            file_lock::Refusal::WaitsForItself => EDEADLK,
            file_lock::Refusal::NoRange => EINVAL,
        }
    }
}

fn start_of(number: c_int, place: Place, lock: &flock) -> Result<i64, Errno> {
    const FROM_THE_END: i16 = 2;
    let base = match lock.l_whence {
        0 => Some(0),
        1 => open_files::seek(number, 0, FROM_HERE),
        FROM_THE_END => match place {
            Place::File(path) => crate::files::status(path, true).ok().map(|(status, _)| status.size.cast_signed()),
            Place::Opening(_) => Some(0),
        },
        _ => None,
    };
    base.and_then(|base| base.checked_add(lock.l_start)).filter(|&start| start >= 0).ok_or(EINVAL)
}

fn resize(a: &Arguments) -> Result<(), Errno> {
    let has_size = matches!(sort(a.int(0)).ok_or(EBADF)?, Sort::File | Sort::Memory);
    if !has_size || a.signed(1) < 0 {
        return Err(EINVAL);
    }
    open_files::may_write(a.int(0)).then_some(()).ok_or(EINVAL)?;
    check_growth(a.process()?, Status::of_open(a.int(0))?.size(), a.word(1))?;
    open_files::resize(a.int(0), a.signed(1)).ok_or(EFBIG)
}

fn seek(a: &Arguments) -> Result<i64, Errno> {
    const LAST_ORDINARY: c_int = 2;
    const TO_DATA: c_int = 3;
    const TO_HOLE: c_int = 4;
    let (number, offset, from) = (a.int(0), a.signed(1), a.int(2));
    let has_places = matches!(sort(number).ok_or(EBADF)?, Sort::File | Sort::Memory);
    match from {
        _ if !has_places => Err(ESPIPE),
        0..=LAST_ORDINARY => open_files::seek(number, offset, from).ok_or(EINVAL),
        // Programs that copy only the parts with data take this error for the end of the file.
        TO_DATA | TO_HOLE => open_files::seek(number, offset, from).ok_or(ENXIO),
        _ => Err(EINVAL),
    }
}

fn missing(number: c_int, otherwise: Errno) -> Errno {
    if sort(number).is_some() { otherwise } else { EBADF }
}

#[derive(Clone, Copy)]
enum LockCommand {
    Ask,
    Set,
    SetAndWait,
}

fn lock_range(a: &Arguments, command: LockCommand, is_of_opening: bool) -> Result<(), Errno> {
    let lock = a.read::<flock>(2)?;
    let kind = lock.l_type.into();
    let is_known = matches!(kind, READ_RANGE | WRITE_RANGE)
        || kind == UNLOCK_RANGE && (is_of_opening || !matches!(command, LockCommand::Ask));
    if !is_known || is_of_opening && lock.l_pid != 0 {
        return Err(EINVAL);
    }
    let file = open_files::lockable(a.int(0)).ok_or(EBADF)?;
    let owner = if is_of_opening { file.owner() } else { Owner::Process(a.process()?.id()) };
    let range = Range { start: start_of(a.int(0), file.place(), &lock)?, len: lock.l_len };
    if !matches!(command, LockCommand::Ask) {
        file.allows(kind).then_some(()).ok_or(EBADF)?;
        let waits = matches!(command, LockCommand::SetAndWait);
        return Ok(file_lock::lock_range(file.place(), owner, kind, range, waits)?);
    }
    let found = match file_lock::find_conflict(file.place(), owner, kind, range) {
        Some((owner, kind, Range { start, len })) => {
            let l_pid = if let Owner::Process(id) = owner { id } else { -1 };
            flock { l_type: kind as i16, l_pid, l_start: start, l_len: len, l_whence: 0 }
        }
        None => flock { l_type: UNLOCK_RANGE as i16, ..lock },
    };
    a.write(2, found)
}

const KEEPS_PACKETS: u64 = 0x4000;

fn flags(number: c_int) -> Result<c_int, Errno> {
    let access = open_files::access(number).ok_or(EBADF)?;
    let how = match (access.may_read, access.may_write) {
        (_, false) => 0,
        (false, true) => WRITE_ONLY,
        (true, true) => READ_AND_WRITE,
    };
    let appends = if access.appends { APPEND } else { 0 };
    let does_not_wait = if open_files::waits(number) { 0 } else { DO_NOT_WAIT };
    let signals = if open_files::signals_changes(number) { SIGNALS_CHANGES } else { 0 };
    let keeps_packets = open_files::pipe_index(number, true).is_some_and(pipe::keeps_packets_apart);
    let packets = if keeps_packets { KEEPS_PACKETS } else { 0 };
    Ok((how | appends | does_not_wait | signals | packets) as c_int)
}

fn any_end(number: c_int) -> Result<usize, Errno> {
    let end = |writes| open_files::pipe_index(number, writes);
    end(false).or_else(|| end(true)).ok_or_else(|| missing(number, EBADF))
}

fn control(a: &Arguments) -> Result<c_int, Errno> {
    const FLAGS: c_int = 3;
    const SET_FLAGS: c_int = 4;
    const SET_OWNER: c_int = 8;
    const OWNER: c_int = 9;
    const SET_OWNER_AND_KIND: c_int = 15;
    const OWNER_AND_KIND: c_int = 16;
    const PROCESS: c_int = 1;
    const GROUP: c_int = 2;
    const SET_PIPE_SIZE: c_int = 1031;
    const PIPE_SIZE: c_int = 1032;
    const ADD_SEALS: c_int = 1033;
    const SEALS: c_int = 1034;
    let (number, command) = (a.int(0), a.int(1));
    match command {
        FLAGS => flags(number),
        SET_FLAGS => {
            open_files::set_signals_changes(number, a.flag(2, SIGNALS_CHANGES))
                .ok_or_else(|| missing(number, EINVAL))?;
            if let Some(pipe) = open_files::pipe_index(number, true) {
                pipe::keep_packets_apart(pipe, a.flag(2, KEEPS_PACKETS)).ok_or(ENOMEM)?;
            }
            open_files::append_from_now_on(number, a.flag(2, APPEND));
            set_waits(number, !a.flag(2, DO_NOT_WAIT));
            Ok(0)
        }
        OWNER => open_files::owner(number).ok_or(EBADF),
        SET_OWNER => {
            open_files::set_owner(number, a.int(2)).ok_or(EBADF)?;
            Ok(0)
        }
        OWNER_AND_KIND => {
            let owner = open_files::owner(number).ok_or(EBADF)?;
            a.write(2, if owner < 0 { [GROUP, -owner] } else { [PROCESS, owner] })?;
            Ok(0)
        }
        SET_OWNER_AND_KIND => {
            let owner = match a.read::<[c_int; 2]>(2)? {
                [PROCESS, id] => id,
                [GROUP, id] => -id,
                _ => return Err(EINVAL),
            };
            open_files::set_owner(number, owner).ok_or(EBADF)?;
            Ok(0)
        }
        DUPLICATE | DUPLICATE_UNTIL_EXEC => {
            let most = limits::get(a.process()?, Limit::Files);
            sort(number).ok_or(EBADF)?;
            u64::try_from(a.int(2)).ok().filter(|&start| start < most).ok_or(EINVAL)?;
            open_files::control(number, command, a.int(2).into()).ok_or(EMFILE)
        }
        PIPE_SIZE => Ok(pipe::size(any_end(number)?) as c_int),
        SET_PIPE_SIZE => {
            let wanted = usize::try_from(a.int(2)).map_err(|_| EINVAL)?;
            let size = pipe::resize(any_end(number)?, wanted).map_err(|reason| match reason {
                NotResized::TooLarge => EPERM,
                NotResized::HoldsMore => EBUSY,
            })?;
            Ok(size as c_int)
        }
        ADD_SEALS | SEALS => {
            let more = if command == ADD_SEALS { a.word(2) as u32 } else { 0 };
            let seals = open_files::seal(number, more).ok_or(EINVAL)?;
            Ok(if command == SEALS { seals.cast_signed() } else { 0 })
        }
        5 | 36 => lock_range(a, LockCommand::Ask, command == 36).map(|()| 0),
        6 | 37 => lock_range(a, LockCommand::Set, command == 37).map(|()| 0),
        7 | 38 => lock_range(a, LockCommand::SetAndWait, command == 38).map(|()| 0),
        _ => open_files::control(number, command, a.signed(2)).ok_or_else(|| missing(number, EINVAL)),
    }
}

fn lock_file(a: &Arguments) -> Result<(), Errno> {
    let file = open_files::lockable(a.int(0)).ok_or(EBADF)?;
    file_lock::is_whole_lock(a.int(1)).then_some(()).ok_or(EINVAL)?;
    Ok(file_lock::lock_file(file.place(), file.owner(), a.int(1))?)
}

fn check_advice(a: &Arguments) -> Result<(), Errno> {
    const LAST_KNOWN: u64 = 5;
    sort(a.int(0)).ok_or(EBADF)?;
    if open_files::is_pipe(a.int(0)) {
        return Err(ESPIPE);
    }
    if a.word(3) > LAST_KNOWN || a.signed(2) < 0 { Err(EINVAL) } else { Ok(()) }
}

fn send_file(a: &Arguments) -> Result<usize, Errno> {
    let mut offset = if a.has(2) { Some(a.read::<u64>(2)?) } else { None };
    if offset.is_some_and(|offset| offset.cast_signed() < 0) {
        return Err(EINVAL);
    }
    let sent = open_files::send_file(a.int(0), a.int(1), offset.as_mut(), a.len(3)).ok_or(EBADF)??;
    if let Some(offset) = offset {
        a.write(2, offset)?;
    }
    Ok(sent)
}

fn copy_part(a: &Arguments, starts: [Option<u64>; 2], done: usize, part: &mut [u8]) -> Result<usize, Errno> {
    let (from, to) = (a.int(0), a.int(2));
    let at = starts.map(|start| start.map(|start| start.saturating_add(done as u64).cast_signed()));
    let len = match at[0] {
        Some(at) => open_files::read_at(from, part, at).ok_or(EIO)?,
        None => transfer::read_part(from, part, true)?,
    };
    match at[1] {
        _ if len == 0 => Ok(0),
        Some(at) => write_at(to, &part[..len], at),
        None => write(to, &part[..len]),
    }
}

fn copy_file_range(a: &Arguments) -> Result<usize, Errno> {
    const PART: usize = 64 * 1024;
    if a.has(5) {
        return Err(EINVAL);
    }
    let access = [a.int(0), a.int(2)].map(|number| open_files::access(number).filter(|_| is_file(number)));
    let [Some(from), Some(to)] = access else { return Err(missing(a.int(0), missing(a.int(2), EINVAL))) };
    if !from.may_read || !to.may_write || to.appends {
        return Err(EBADF);
    }
    let start = |at: usize| if a.has(at) { a.read::<u64>(at).map(Some) } else { Ok(None) };
    let (starts, len) = ([start(1)?, start(3)?], length(a, 4)?);
    let mut part = Vec::new();
    part.try_reserve_exact(PART.min(len)).map_err(|_| ENOMEM)?;
    part.resize(PART.min(len), 0);
    let mut done = 0;
    while done < len {
        let room = part.len().min(len - done);
        match copy_part(a, starts, done, &mut part[..room]) {
            Ok(0) => break,
            Ok(copied) => done += copied,
            Err(error) if done == 0 => return Err(error),
            Err(_) => break,
        }
    }
    for (at, start) in [1, 3].into_iter().zip(starts) {
        if let Some(start) = start {
            a.write(at, start + done as u64)?;
        }
    }
    Ok(done)
}

fn is_file(number: c_int) -> bool {
    matches!(sort(number), Some(Sort::File))
}

fn new_memory_file(a: &Arguments) -> Result<c_int, Errno> {
    const CLOSE_AT_EXEC: u64 = 1;
    let name = if a.has(0) { a.text(0)? } else { b"memfd".into() };
    let number = open_files::new_memory_file(&name).ok_or(EMFILE)?;
    if a.flag(1, CLOSE_AT_EXEC) {
        set_ends_at_exec(number, true);
    }
    Ok(number)
}

/// Blocks belong to a file only once something is in them, so each hole gets zeros.
fn check_growth(process: Process, before: u64, size: u64) -> Result<(), Errno> {
    if size > before && size > limits::get(process, Limit::FileSize) {
        signals::send_or_end(process, FILE_TOO_LARGE);
        return Err(EFBIG);
    }
    Ok(())
}

fn fill_holes(process: Process, path: &Path, start: i64, end: i64) -> Result<(), Errno> {
    const AT_ONCE: usize = 256 << 10;
    const TO_DATA: c_int = 3;
    const TO_HOLE: c_int = 4;
    let mut zeros = Vec::new();
    zeros.try_reserve_exact(AT_ONCE).map_err(|_| ENOMEM)?;
    zeros.resize(AT_ONCE, 0_u8);
    let size = files::status(path.bytes(), true).map_err(|_| EBADF)?.0.size.cast_signed();
    let next = |from: i64, kind| {
        let found = files::seek(path.bytes(), from.cast_unsigned(), kind == TO_HOLE);
        found.map_or(size.max(from), u64::cast_signed)
    };
    let mut at = start;
    while at < end {
        let hole = if at < size { next(at, TO_HOLE).min(size) } else { at };
        let hole_end = if hole < size { next(hole, TO_DATA) } else { end };
        at = hole;
        while at < hole_end.min(end) {
            if process.is_killed() {
                return Err(EINTR);
            }
            let len = (hole_end.min(end) - at).min(AT_ONCE as i64) as usize;
            at += files::write_at(path.bytes(), at.cast_unsigned(), &zeros[..len])? as i64;
        }
        if hole >= size {
            break;
        }
    }
    Ok(())
}

fn make_room(a: &Arguments) -> Result<(), Errno> {
    const KEEPS_SIZE: c_int = 1;
    const MAKES_HOLE: c_int = 2;
    const LARGEST: i64 = 1 << 44;
    let (number, way, offset, len) = (a.int(0), a.int(1), a.signed(2), a.signed(3));
    let sort = sort(number).ok_or(EBADF)?;
    if offset < 0 || len <= 0 {
        return Err(EINVAL);
    }
    let access = open_files::access(number).filter(|access| access.may_write).ok_or(EBADF)?;
    let end = offset.checked_add(len).filter(|&end| end <= LARGEST).ok_or(EFBIG)?;
    let size = match sort {
        Sort::File | Sort::Memory => Status::of_open(number)?.size(),
        _ if Status::of_open(number)?.is_pipe() => return Err(ESPIPE),
        _ => return Err(ENODEV),
    };
    let is_inside = end.cast_unsigned() <= size;
    check_growth(a.process()?, size, end.cast_unsigned())?;
    match sort {
        Sort::File if way == KEEPS_SIZE | MAKES_HOLE => {
            let path = open_files::path_of(number).ok_or(EBADF)?;
            files::punch(path.bytes(), offset.cast_unsigned(), len.cast_unsigned())?;
            Ok(())
        }
        Sort::File if way == 0 || way == KEEPS_SIZE && is_inside => {
            let path = open_files::path_of(number).ok_or(EBADF)?;
            let space = files::space(path.bytes()).ok_or(EOPNOTSUPP)?;
            let free = u64::from(space.free_blocks) * space.block_size as u64;
            (end.cast_unsigned().saturating_sub(size) <= free).then_some(()).ok_or(ENOSPC)?;
            fill_holes(a.process()?, &path, offset, end)?;
            if access.is_flushed && !storage::flush_all() { Err(EIO) } else { Ok(()) }
        }
        Sort::Memory if way == 0 || way == KEEPS_SIZE && is_inside => {
            let has_room = is_inside || open_files::resize(number, end).is_some();
            has_room.then_some(()).ok_or(ENOSPC)
        }
        _ => Err(EOPNOTSUPP),
    }
}

fn new_event(a: &Arguments, flags: u64) -> Result<c_int, Errno> {
    let pairs = [(1, EFD_SEMAPHORE), (DO_NOT_WAIT, EFD_NONBLOCK), (CLOSE_AT_EXEC, EFD_CLOEXEC)];
    let own = pairs.iter().filter(|(linux, _)| flags & linux != 0).fold(0, |all, (_, own)| all | *own as c_int);
    open_files::new_event(a.word(0) as u32, own).ok_or(EMFILE)
}

fn watch_path(a: &Arguments) -> Result<c_int, Errno> {
    let mask = a.word(2) as u32;
    let has = |flag: u32| mask & flag == flag;
    if mask & watch::EVERYTHING == 0 || has(watch::ADDS | watch::ONLY_NEW) {
        return Err(EINVAL);
    }
    let path = a.path(1)?;
    let path = if has(watch::LINKS_THEMSELVES) { path } else { without_links(path)? };
    if !Status::of_path(path.bytes(), true)?.is_directory() && has(watch::ONLY_DIRECTORIES) {
        return Err(ENOTDIR);
    }
    let added = open_files::watch_path(a.int(0), path.bytes(), mask);
    added.ok_or(if sort(a.int(0)).is_none() { EBADF } else { EINVAL })?.map_err(|refused| match refused {
        watch::Refused::IsThere => EEXIST,
        watch::Refused::NoRoom => ENOSPC,
    })
}

fn new_watches(flags: u64) -> Result<c_int, Errno> {
    let number = open_files::new_watches().ok_or(EMFILE)?;
    set_flags(number, flags);
    Ok(number)
}

fn flush(a: &Arguments) -> Result<(), Errno> {
    if !matches!(sort(a.int(0)).ok_or(EBADF)?, Sort::File | Sort::Memory) {
        return Err(EINVAL);
    }
    storage::flush_all().then_some(()).ok_or(EIO)
}

calls! {
    read 0 |a| => read_all(a)?;
    write 1 |a| => write_all(a)?;
    close 3 |a| => close(a)?;
    lseek 8 |a| => seek(a)?;
    pread64 17 |a| => read_at(a)?;
    pwrite64 18 |a| => user::take_in_parts(a.word(1), length(a, 2)?, |data, done| write_at(a.int(0), data, a.signed(3) + done as i64))?;
    readv 19 |a| => read_parts(a, None)?;
    writev 20 |a| => write_parts(a, None)?;
    pipe 22 |a| => open_pipe(a, 0)?;
    dup 32 |a| => open_files::control(a.int(0), DUPLICATE, 0).ok_or_else(|| missing(a.int(0), EMFILE))?;
    dup2 33 |a| => open_files::dup2(a.int(0), a.int(1)).ok_or(EBADF)?;
    sendfile 40 |a| => send_file(a)?;
    fcntl 72 |a| => control(a)?;
    flock 73 |a| => lock_file(a)?;
    fsync 74 |a| => flush(a)?;
    fdatasync 75 |a| => flush(a)?;
    ftruncate 77 |a| => resize(a)?;
    sync 162 |_a| => { storage::flush_all(); };
    syncfs 306 |a| => { sort(a.int(0)).ok_or(EBADF)?; storage::flush_all().then_some(()).ok_or(EIO)? };
    readahead 187 |_a| => ();
    fadvise64 221 |a| => check_advice(a)?;
    inotify_init 253 |_a| => new_watches(0)?;
    inotify_add_watch 254 |a| => watch_path(a)?;
    inotify_rm_watch 255 |a| => open_files::stop_watching(a.int(0), a.int(1)).ok_or(EINVAL)?;
    eventfd 284 |a| => new_event(a, 0)?;
    fallocate 285 |a| => make_room(a)?;
    eventfd2 290 |a| => new_event(a, a.word(1))?;
    dup3 292 |a| => duplicate_to(a)?;
    pipe2 293 |a| => open_pipe(a, a.word(1))?;
    inotify_init1 294 |a| => new_watches(a.word(0))?;
    preadv 295 |a| => read_parts(a, Some(from_the_start(a)?))?;
    pwritev 296 |a| => write_parts(a, Some(from_the_start(a)?))?;
    memfd_create 319 |a| => new_memory_file(a)?;
    sync_file_range 277 |a| => flush(a)?;
    copy_file_range 326 |a| => copy_file_range(a)?;
    preadv2 327 |a| => { check_ways(a)?; read_parts(a, offset_if_any(a)?)? };
    pwritev2 328 |a| => { check_ways(a)?; write_parts(a, offset_if_any(a)?)? };
    pidfd_open 434 |a| => open_process(a)?;
    close_range 436 |a| => open_files::close_range(a.word(0) as u32, a.word(1) as u32, a.int(2)).ok_or(EINVAL)?;
}
