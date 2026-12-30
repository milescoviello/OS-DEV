use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::{EAGAIN, EDEADLK, EFAULT, EINTR, EINVAL, ENOMEM, ENOSYS, EPERM, ESRCH, ETIMEDOUT, Errno};
use super::time::{Time, end_of_wait};
use super::{Arguments, calls};
use crate::futex::{self, EVERY_BIT, Ended, Moved, Wanted};
use crate::processes::Process;
use crate::timer::Deadline;
use crate::{task, user};

const REAL_TIME: u64 = 256;

fn wait(all: &[Wanted], end: Option<Deadline>) -> Result<usize, Errno> {
    match futex::wait(all, end) {
        Ended::Woken(index) => Ok(index),
        Ended::WasDifferent => Err(EAGAIN),
        Ended::TimeIsOver => Err(ETIMEDOUT),
        Ended::Interrupted => Err(EINTR),
    }
}

fn wait_for_one(a: &Arguments, bits: u32, is_until: bool) -> Result<usize, Errno> {
    let wanted = Wanted::new(a.process()?, a.word(0), a.int(2), bits).ok_or(EFAULT)?;
    if a.read::<c_int>(0)? != a.int(2) {
        return Err(EAGAIN);
    }
    let end = a.has(3).then(|| end_of_wait(a.read::<Time>(3)?, is_until, a.flag(1, REAL_TIME))).transpose()?;
    wait(&[wanted], end).map(|_| 0)
}

fn change_and_wake(a: &Arguments, second: u64, [most, most_of_second]: [usize; 2]) -> Result<usize, Errno> {
    let code = a.int(5);
    let (operation, comparison) = (code >> 28 & 0xF, code >> 24 & 0xF);
    let (given, limit) = (code << 8 >> 20, code << 20 >> 20);
    let is_bit_number = operation & 8 != 0;
    let given = if is_bit_number { 1_i32.wrapping_shl(given.cast_unsigned()) } else { given };
    let change: fn(i32, i32) -> i32 = match operation & 7 {
        0 => |_, given| given,
        1 => i32::wrapping_add,
        2 => |now, given| now | given,
        3 => |now, given| now & !given,
        4 => |now, given| now ^ given,
        _ => return Err(ENOSYS),
    };
    let is_right: fn(&i32, &i32) -> bool = match comparison {
        0 => i32::eq,
        1 => i32::ne,
        2 => i32::lt,
        3 => i32::le,
        4 => i32::gt,
        5 => i32::ge,
        _ => return Err(ENOSYS),
    };
    let process = a.process()?;
    let before = user::update(second, |now| change(now.cast_signed(), given).cast_unsigned()).ok_or(EFAULT)?;
    let woken = futex::wake(process, a.word(0), most).ok_or(EFAULT)?;
    let is_second_due = is_right(&before.cast_signed(), &limit);
    let of_second = if is_second_due { futex::wake(process, second, most_of_second).ok_or(EFAULT)? } else { 0 };
    Ok(woken + of_second)
}

fn wake_or_move(a: &Arguments, second: u64, most: [usize; 2], expected: Option<c_int>) -> Result<usize, Errno> {
    a.read::<c_int>(4)?;
    match futex::wake_or_move(a.process()?, [a.word(0), second], most, expected) {
        Moved::Waiters(count) => Ok(count),
        Moved::WasDifferent => Err(EAGAIN),
        Moved::NoSuchWord => Err(EFAULT),
    }
}

const OWNER: u32 = 0x3FFF_FFFF;
const OWNER_DIED: u32 = 0x4000_0000;
const HAS_WAITERS: u32 = 0x8000_0000;

/// Linux programs get no real-time priority here, so there is none that the owner of a lock could inherit.
fn lock(a: &Arguments, end: Option<Deadline>, waits: bool) -> Result<usize, Errno> {
    let (process, own) = (a.process()?, task::id().cast_unsigned());
    // Others can still wait when this thread gets the lock after a wait of its own.
    let mut taken = own;
    loop {
        let before = user::update(a.word(0), |now| match now & OWNER {
            0 => now & OWNER_DIED | taken,
            owner if owner == own || !waits => now,
            _ => now | HAS_WAITERS,
        });
        let before = before.ok_or(EFAULT)?;
        match before & OWNER {
            0 => return Ok(0),
            owner if owner == own => return Err(EDEADLK),
            _ if !waits => return Err(EAGAIN),
            owner => Process::with_thread(owner.cast_signed()).ok_or(ESRCH)?,
        };
        let expected = (before | HAS_WAITERS).cast_signed();
        match wait(&[Wanted::new(process, a.word(0), expected, EVERY_BIT).ok_or(EFAULT)?], end) {
            Ok(_) | Err(EAGAIN) => taken = own | HAS_WAITERS,
            Err(error) => return Err(error),
        }
    }
}

fn unlock(a: &Arguments) -> Result<usize, Errno> {
    let own = task::id().cast_unsigned();
    let before = user::update(a.word(0), |now| if now & OWNER == own { 0 } else { now }).ok_or(EFAULT)?;
    if before & OWNER != own {
        return Err(EPERM);
    }
    if before & HAS_WAITERS != 0 {
        futex::wake(a.process()?, a.word(0), 1).ok_or(EFAULT)?;
    }
    Ok(0)
}

fn use_futex(a: &Arguments) -> Result<usize, Errno> {
    const OPERATION: c_int = 0x7F;
    const LOCK: c_int = 6;
    const LOCK_BY_ANY_CLOCK: c_int = 13;
    let (address, second, bits) = (a.word(0), a.word(4), a.int(5).cast_unsigned());
    let most = [a.int(2), a.int(3)].map(|count| count.max(0) as usize);
    let operation = a.int(1) & OPERATION;
    let has_second = matches!(operation, 3..=5);
    let has_bits = matches!(operation, 9 | 10);
    if !address.is_multiple_of(4) || has_second && !second.is_multiple_of(4) || has_bits && bits == 0 {
        return Err(EINVAL);
    }
    a.read::<c_int>(0)?;
    match operation {
        0 => wait_for_one(a, EVERY_BIT, false),
        9 => wait_for_one(a, bits, true),
        1 => futex::wake(a.process()?, address, most[0]).ok_or(EFAULT),
        10 => futex::wake_some(a.process()?, address, most[0], bits).ok_or(EFAULT),
        3 => wake_or_move(a, second, most, None),
        4 => wake_or_move(a, second, most, Some(a.int(5))),
        5 => change_and_wake(a, second, most),
        LOCK | LOCK_BY_ANY_CLOCK => {
            let is_real_time = operation == LOCK || a.flag(1, REAL_TIME);
            let end = a.has(3).then(|| end_of_wait(a.read::<Time>(3)?, true, is_real_time)).transpose()?;
            lock(a, end, true)
        }
        7 => unlock(a),
        8 => lock(a, None, false),
        _ => Err(ENOSYS),
    }
}

fn wait_for_any(a: &Arguments) -> Result<usize, Errno> {
    const MOST: usize = 128;
    const WORD_BYTES: u64 = 24;
    const OF_32_BITS: u64 = 2;
    const PRIVATE: u64 = 128;
    let count = a.word(1) as usize;
    if !(1..=MOST).contains(&count) || a.int(2) != 0 || a.has(3) && !matches!(a.int(4), 0 | 1) {
        return Err(EINVAL);
    }
    let mut all = Vec::new();
    all.try_reserve(count).map_err(|_| ENOMEM)?;
    for index in 0..count as u64 {
        let mut words = [0; 3];
        user::read_words(a.word(0).wrapping_add(index * WORD_BYTES), &mut words).then_some(()).ok_or(EFAULT)?;
        let [expected, address, flags] = words;
        if flags & !PRIVATE != OF_32_BITS || !address.is_multiple_of(4) {
            return Err(EINVAL);
        }
        user::is_range_ready(address, 4).then_some(()).ok_or(EFAULT)?;
        all.push(Wanted::new(a.process()?, address, expected as i32, EVERY_BIT).ok_or(EFAULT)?);
    }
    let end = a.has(3).then(|| end_of_wait(a.read::<Time>(3)?, true, a.int(4) == 0)).transpose()?;
    wait(&all, end)
}

calls! {
    futex 202 |a| => use_futex(a)?;
    futex_waitv 449 |a| => wait_for_any(a)?;
}
