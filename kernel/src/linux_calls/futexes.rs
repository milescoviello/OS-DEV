use alloc::vec::Vec;
use core::ffi::c_int;

use super::errors::{EAGAIN, EFAULT, EINTR, EINVAL, ENOMEM, ENOSYS, ETIMEDOUT, Errno};
use super::time::{Time, ms_rounded_up, now_ms};
use super::{Arguments, calls};
use crate::futex::{self, EVERY_BIT, Ended, Moved, Wanted};
use crate::user;

fn time_left(time: Time, is_real_time: bool) -> u64 {
    ms_rounded_up(time).saturating_sub(now_ms(is_real_time)).max(0).cast_unsigned()
}

fn wait(all: &[Wanted], most_ms: Option<u64>) -> Result<usize, Errno> {
    match futex::wait(all, most_ms) {
        Ended::Woken(index) => Ok(index),
        Ended::WasDifferent => Err(EAGAIN),
        Ended::TimeIsOver => Err(ETIMEDOUT),
        Ended::Interrupted => Err(EINTR),
    }
}

fn wait_for_one(a: &Arguments, bits: u32, is_until: bool) -> Result<usize, Errno> {
    const REAL_TIME: u64 = 256;
    let wanted = Wanted::new(a.process()?, a.word(0), a.int(2), bits).ok_or(EFAULT)?;
    if a.read::<c_int>(0)? != a.int(2) {
        return Err(EAGAIN);
    }
    let most_ms = match a.has(3).then(|| a.read::<Time>(3)).transpose()? {
        Some(time) if is_until => Some(time_left(time, a.flag(1, REAL_TIME))),
        time => time.map(|time| ms_rounded_up(time).max(0).cast_unsigned()),
    };
    wait(&[wanted], most_ms).map(|_| 0)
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

fn use_futex(a: &Arguments) -> Result<usize, Errno> {
    const OPERATION: c_int = 0x7F;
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
    let end = a.has(3).then(|| a.read::<Time>(3)).transpose()?;
    wait(&all, end.map(|time| time_left(time, a.int(4) == 0)))
}

calls! {
    futex 202 |a| => use_futex(a)?;
    futex_waitv 449 |a| => wait_for_any(a)?;
}
