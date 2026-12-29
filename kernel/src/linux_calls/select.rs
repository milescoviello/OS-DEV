use core::cell::RefCell;
use core::ffi::c_int;

use super::errors::*;
use super::signals::with_mask_from;
use super::time::{NS_PER_MS, NS_PER_SECOND, Time};
use super::waiting::look_until;
use super::{Arguments, calls};
use crate::descriptors::polling::{self, Again};
use crate::descriptors::{listing, programs as open_files};
use crate::timer::Deadline;
use crate::user;

const MOST: usize = 1024;
const WORD_BITS: usize = 64;
const WORDS: usize = MOST / WORD_BITS;
const SETS: usize = 3;

const IN: u32 = 0x01;
const URGENT: u32 = 0x02;
const OUT: u32 = 0x04;
const ERROR: u32 = 0x08;
const HANG_UP: u32 = 0x10;
const NOT_OPEN: u32 = 0x20;

type Set = [u64; WORDS];

/// What each set asks for, and what counts as ready in it.
const ASKS: [(u32, u32); SETS] = [(IN, IN | ERROR | HANG_UP), (OUT, OUT | ERROR), (URGENT, URGENT)];

fn has(set: &Set, number: usize) -> bool {
    set[number / WORD_BITS] >> (number % WORD_BITS) & 1 != 0
}

fn read_set(address: u64, words: usize) -> Result<Set, Errno> {
    let mut bytes = [0; WORDS * 8];
    if address != 0 {
        user::read(address, &mut bytes[..words * 8]).then_some(()).ok_or(EFAULT)?;
    }
    let mut set = [0; WORDS];
    set.iter_mut().zip(bytes.as_chunks().0).for_each(|(word, bytes)| *word = u64::from_le_bytes(*bytes));
    Ok(set)
}

fn write_set(address: u64, words: usize, set: &Set) -> Result<(), Errno> {
    if address == 0 {
        return Ok(());
    }
    let bytes: [[u8; 8]; WORDS] = set.map(u64::to_le_bytes);
    user::write(address, &bytes.as_flattened()[..words * 8]).then_some(()).ok_or(EFAULT)
}

fn select(a: &Arguments, end: Option<Deadline>) -> Result<usize, Errno> {
    let count = usize::try_from(a.int(0)).map_err(|_| EINVAL)?.min(MOST);
    let (process, words) = (a.process()?, count.div_ceil(WORD_BITS));
    let addresses = [a.word(1), a.word(2), a.word(3)];
    let mut asked = [[0; WORDS]; SETS];
    for (set, address) in asked.iter_mut().zip(addresses) {
        *set = read_set(address, words)?;
    }
    let numbers = || (0..count).filter(|&number| asked.iter().any(|set| has(set, number)));
    let state = |number: usize, wanted| open_files::ready(process, number as c_int, wanted);
    if numbers().any(|number| state(number, 0) & NOT_OPEN != 0) {
        return Err(EBADF);
    }
    let found = RefCell::new([[0; WORDS]; SETS]);
    let look = || {
        let mut ready_count = 0;
        for number in numbers() {
            for ((set, found), (wanted, counts)) in asked.iter().zip(found.borrow_mut().iter_mut()).zip(ASKS) {
                if has(set, number) && state(number, wanted) & counts != 0 {
                    found[number / WORD_BITS] |= 1 << (number % WORD_BITS);
                    ready_count += 1;
                }
            }
        }
        (ready_count > 0).then_some(ready_count)
    };
    let report = || numbers().for_each(|number| listing::report_one(number as c_int));
    let hear = |joins| {
        let wanted =
            |number| ASKS.iter().zip(&asked).filter(|(_, set)| has(set, number)).map(|((wanted, _), _)| wanted).sum();
        let again = numbers().map(|number| polling::hear(process, number as c_int, wanted(number), joins)).min();
        again.unwrap_or(Again::WhenWoken)
    };
    let ready_count = look_until(end, hear, look, report)?.unwrap_or(0);
    for (address, set) in addresses.into_iter().zip(found.into_inner()) {
        write_set(address, words, &set)?;
    }
    Ok(ready_count)
}

/// Linux writes back how much of the time was left, and programs count on it.
fn with_time(a: &Arguments, units_per_ms: i64) -> Result<usize, Errno> {
    if !a.has(4) {
        return select(a, None);
    }
    let [seconds, part] = a.read::<Time>(4)?;
    let ns_per_unit = NS_PER_MS / units_per_ms;
    let ns = part.checked_mul(ns_per_unit).filter(|_| seconds >= 0 && part >= 0).ok_or(EINVAL)?;
    let ns = seconds.saturating_mul(NS_PER_SECOND).saturating_add(ns).cast_unsigned();
    let end = Deadline::after_ns(ns);
    let result = select(a, Some(end));
    let left = end.left_ns().cast_signed();
    a.write(4, [left / NS_PER_SECOND, left % NS_PER_SECOND / ns_per_unit])?;
    result
}

fn mask_address(a: &Arguments) -> Result<u64, Errno> {
    if a.has(5) { Ok(a.read::<[u64; 2]>(5)?[0]) } else { Ok(0) }
}

calls! {
    select 23 waits |a| => with_time(a, 1000)?;
    pselect6 270 waits |a| => { let mask = mask_address(a)?; with_mask_from(a, mask, |a| with_time(a, NS_PER_MS))? };
}
