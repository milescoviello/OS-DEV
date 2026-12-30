use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::*;
use super::time::{Time, end_of_wait};
use super::{Arguments, calls};
use crate::ipc::keyed::{self, Change, DOES_NOT_WAIT, Message, Owner, QUEUES, Refused, SEGMENTS, SETS, Semaphore};
use crate::mappings::programs::{self as mappings, ANYWHERE, At, Sharing};
use crate::memory::PAGE;
use crate::processes::identity::{READ, WRITE};
use crate::user;

const REMOVE: c_int = 0;
const CHANGE: c_int = 1;
const LOOK: c_int = 2;

const OWNER: usize = 6;

impl From<Refused> for Errno {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Exists => EEXIST,
            Refused::NotThere => ENOENT,
            Refused::NotAllowed => EACCES,
            Refused::Wrong => EINVAL,
            Refused::TooLarge => ERANGE,
            Refused::TooLong => E2BIG,
            Refused::NoRoom => ENOSPC,
            Refused::NoMemory => ENOMEM,
            Refused::TryAgain => EAGAIN,
            Refused::Interrupted => EINTR,
            Refused::Removed => EIDRM,
        }
    }
}

fn pair(low: u32, high: u32) -> u64 {
    u64::from(low) | u64::from(high) << 32
}

fn described<const LEN: usize>(owner: &Owner, rest: &[u64]) -> [u64; LEN] {
    let [user, group] = owner.ids;
    let mut words = [0; LEN];
    words[0] = pair(owner.key.cast_unsigned(), user);
    words[1] = pair(group, owner.creator[0]);
    words[2] = pair(owner.creator[1], owner.mode);
    words[OWNER..][..rest.len()].copy_from_slice(rest);
    words
}

fn new_owner(a: &Arguments, at: usize) -> Result<([u32; 2], u32), Errno> {
    let words = a.read::<[u64; OWNER]>(at)?;
    Ok(([(words[0] >> 32) as u32, words[1] as u32], (words[2] >> 32) as u32))
}

fn attach(a: &Arguments) -> Result<u64, Errno> {
    const ONLY_READS: u64 = 0o10000;
    const ROUNDS_DOWN: u64 = 0o20000;
    let only_reads = a.flag(2, ONLY_READS);
    let start = if a.flag(2, ROUNDS_DOWN) { a.word(1) & !(PAGE - 1) } else { a.word(1) };
    if start % PAGE != 0 {
        return Err(EINVAL);
    }
    let (file, size) = keyed::file_to_attach(a.int(0), !only_reads)?;
    let at = if start == 0 { ANYWHERE } else { At::IfFree(start) };
    let sharing = if only_reads { Sharing::ToRead } else { Sharing::ToWrite };
    let access = crate::mappings::READ | crate::mappings::WRITE;
    let start_at = crate::mappings::map_memory_file(a.process()?, at, file.file(), size, 0, access, sharing);
    start_at.ok_or(if start == 0 { ENOMEM } else { EINVAL })
}

fn control_segment(a: &Arguments) -> Result<(), Errno> {
    let id = a.int(0);
    match a.int(1) {
        REMOVE => Ok(keyed::remove_segment(id)?),
        CHANGE => {
            let (ids, mode) = new_owner(a, 2)?;
            Ok(SEGMENTS.lock().change_owner(id, ids, mode)?)
        }
        LOOK => {
            let words: [u64; 14] = {
                let mut segments = SEGMENTS.lock();
                let segment = segments.get(id, READ)?;
                let (owner, content) = (segment.owner, &segment.content);
                let [attached, detached] = content.times_s.map(u64::from);
                let processes = pair(content.creator.cast_unsigned(), content.last.cast_unsigned());
                let count = content.count_attached().into();
                described(&owner, &[content.size, attached, detached, owner.changed_s.into(), processes, count])
            };
            a.write(2, words)
        }
        _ => Err(EINVAL),
    }
}

fn send(a: &Arguments) -> Result<(), Errno> {
    const KIND: usize = 8;
    let len = Some(a.len(2)).filter(|&len| len <= keyed::LONGEST_MESSAGE).ok_or(EINVAL)?;
    let message = a.input(1, KIND + len)?;
    let (kind, content) = message.split_first_chunk::<KIND>().ok_or(EINVAL)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    bytes.extend_from_slice(content);
    Ok(keyed::send(a.int(0), Message { kind: i64::from_le_bytes(*kind), bytes }, a.int(3))?)
}

fn receive(a: &Arguments) -> Result<usize, Errno> {
    const KIND: u64 = 8;
    const COPIES: u64 = 0o40000;
    if a.flag(4, COPIES) {
        return Err(ENOSYS);
    }
    let room = usize::try_from(a.signed(2)).map_err(|_| EINVAL)?;
    let message = keyed::receive(a.int(0), room, a.signed(3), a.int(4)).map_err(|refused| match refused {
        Refused::TryAgain => ENOMSG,
        refused => refused.into(),
    })?;
    let is_written =
        user::write(a.word(1), &message.kind.to_le_bytes()) && user::write(a.word(1) + KIND, &message.bytes);
    is_written.then_some(message.bytes.len()).ok_or(EFAULT)
}

fn control_queue(a: &Arguments) -> Result<(), Errno> {
    let id = a.int(0);
    match a.int(1) {
        REMOVE => Ok(keyed::remove_queue(id)?),
        CHANGE => {
            let (ids, mode) = new_owner(a, 2)?;
            Ok(QUEUES.lock().change_owner(id, ids, mode)?)
        }
        LOOK => {
            let words: [u64; 15] = {
                let mut queues = QUEUES.lock();
                let queue = queues.get(id, READ)?;
                let (owner, content) = (queue.owner, &queue.content);
                let [sent, received] = content.times_s.map(u64::from);
                let [sender, receiver] = content.lasts.map(c_int::cast_unsigned);
                let (bytes, count, room) =
                    (content.bytes() as u64, content.count() as u64, keyed::Queue::room() as u64);
                let changed = owner.changed_s.into();
                described(&owner, &[sent, received, changed, bytes, count, room, pair(sender, receiver)])
            };
            a.write(2, words)
        }
        _ => Err(EINVAL),
    }
}

fn change_semaphores(a: &Arguments, longest_at: Option<usize>) -> Result<(), Errno> {
    const UNDO: c_int = 0x1000;
    const SIZE: usize = 6;
    let count = Some(a.len(2)).filter(|&count| count <= keyed::MOST_CHANGES).ok_or(E2BIG)?;
    if count == 0 {
        return Err(EINVAL);
    }
    let end = longest_at.filter(|&at| a.has(at));
    let end = end.map(|at| end_of_wait(a.read::<Time>(at)?, false, false)).transpose()?;
    let bytes = a.input(1, count * SIZE)?;
    let mut changes = Vec::new();
    changes.try_reserve_exact(count).map_err(|_| ENOMEM)?;
    changes.extend(bytes.as_chunks::<SIZE>().0.iter().map(|&[p, q, b, c, f, g]| {
        let flags = c_int::from(u16::from_le_bytes([f, g]));
        Change {
            place: u16::from_le_bytes([p, q]).into(),
            by: i16::from_le_bytes([b, c]).into(),
            waits: flags & DOES_NOT_WAIT == 0,
            is_undone: flags & UNDO != 0,
        }
    }));
    Ok(keyed::change(a.int(0), &changes, end)?)
}

fn all_semaphores(id: c_int, wanted: u32) -> Result<(Owner, Vec<Semaphore>, u32), Errno> {
    let mut sets = SETS.lock();
    let set = sets.get(id, wanted)?;
    let mut copy = Vec::new();
    copy.try_reserve_exact(set.content.semaphores.len()).map_err(|_| ENOMEM)?;
    copy.extend_from_slice(&set.content.semaphores);
    Ok((set.owner, copy, set.content.changed_s))
}

fn control_set(a: &Arguments) -> Result<c_int, Errno> {
    const LAST: c_int = 11;
    const VALUE: c_int = 12;
    const ALL: c_int = 13;
    const SET: c_int = 16;
    const SET_ALL: c_int = 17;
    const SIZE: usize = 2;
    let id = a.int(0);
    let place = usize::try_from(a.int(1)).map_err(|_| EINVAL)?;
    match a.int(2) {
        REMOVE => keyed::remove_set(id)?,
        CHANGE => {
            let (ids, mode) = new_owner(a, 3)?;
            SETS.lock().change_owner(id, ids, mode)?;
        }
        LOOK => {
            let (owner, semaphores, changed) = all_semaphores(id, READ)?;
            let count = semaphores.len() as u64;
            a.write(3, described::<13>(&owner, &[changed.into(), 0, owner.changed_s.into(), 0, count]))?;
        }
        LAST => return Ok(all_semaphores(id, READ)?.1.get(place).ok_or(EINVAL)?.last),
        VALUE => return Ok(all_semaphores(id, READ)?.1.get(place).ok_or(EINVAL)?.value),
        ALL => {
            let (_, semaphores, _) = all_semaphores(id, READ)?;
            let mut out = a.output(3, semaphores.len() * SIZE)?;
            for (to, semaphore) in out.as_chunks_mut::<SIZE>().0.iter_mut().zip(&semaphores) {
                *to = (semaphore.value as u16).to_le_bytes();
            }
            out.give(semaphores.len() * SIZE).ok_or(EFAULT)?;
        }
        SET => SETS.lock().get(id, WRITE)?.content.set_all([(place, a.int(3))].into_iter())?,
        SET_ALL => {
            let count = all_semaphores(id, WRITE)?.1.len();
            let values = a.input(3, count * SIZE)?;
            let values = values.as_chunks::<SIZE>().0.iter().map(|value| u16::from_le_bytes(*value).into());
            SETS.lock().get(id, WRITE)?.content.set_all(values.enumerate())?;
        }
        _ => return Err(EINVAL),
    }
    Ok(0)
}

calls! {
    shmget 29 |a| => keyed::segment(a.int(0), a.word(1), a.int(2))?;
    shmat 30 |a| => attach(a)?;
    shmctl 31 |a| => control_segment(a)?;
    semget 64 |a| => keyed::set(a.int(0), usize::try_from(a.int(1)).map_err(|_| EINVAL)?, a.int(2))?;
    semop 65 waits |a| => change_semaphores(a, None)?;
    semctl 66 |a| => control_set(a)?;
    shmdt 67 |a| => if mappings::detach(a.word(0)) < 0 { Err(EINVAL)? };
    msgget 68 |a| => keyed::queue(a.int(0), a.int(1))?;
    msgsnd 69 waits |a| => send(a)?;
    msgrcv 70 waits |a| => receive(a)?;
    msgctl 71 |a| => control_queue(a)?;
    semtimedop 220 waits |a| => change_semaphores(a, Some(3))?;
}
