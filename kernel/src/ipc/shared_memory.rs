use core::ffi::{c_char, c_int};
use core::fmt::{self, Write};

use alloc::vec::Vec;
use capi::export;

use super::{NAME, Name, bytes};
use crate::lock::Lock;
use crate::log;
use crate::memory::PAGE;
use crate::memory::frames::Frame;

const BLOCKS: usize = 8;
const MOST_PAGES: u64 = 64;
pub const MOST_BYTES: u64 = MOST_PAGES * PAGE;

struct Block {
    name: Name<NAME>,
    frames: Vec<Frame>,
    /// C callers read this list after the lock is free, so it is never moved.
    addresses: Vec<u64>,
}

static ALL: Lock<[Option<Block>; BLOCKS]> = Lock::new([const { None }; BLOCKS]);

impl Block {
    fn new(name: Name<NAME>, pages: usize) -> Option<Self> {
        let (mut frames, mut addresses) = (Vec::new(), Vec::new());
        frames.try_reserve_exact(pages).ok()?;
        addresses.try_reserve_exact(pages).ok()?;
        for _ in 0..pages {
            let frame = Frame::zeroed()?;
            addresses.push(frame.address());
            frames.push(frame);
        }
        Some(Self { name, frames, addresses })
    }
}

fn open(name: &[u8], size: u64) -> Option<(*mut u64, usize)> {
    let name = Name::cut(name)?;
    let pages = size.div_ceil(PAGE).max(1);
    if pages > MOST_PAGES {
        return None;
    }
    let mut all = ALL.lock();
    let known = all.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.name == name));
    let slot = match known {
        Some(slot) => slot,
        None => {
            let slot = all.iter().position(Option::is_none)?;
            all[slot] = Some(Block::new(name, pages as usize)?);
            slot
        }
    };
    let block = all[slot].as_mut()?;
    Some((block.addresses.as_mut_ptr(), block.frames.len()))
}

pub fn unlink(name: &[u8]) -> Option<()> {
    let name = Name::cut(name)?;
    ALL.lock().iter_mut().find(|slot| slot.as_ref().is_some_and(|slot| slot.name == name))?.take()?;
    Some(())
}

fn test() {
    const NAME: &[u8] = b"/check";
    let (first, second) = (open(NAME, 2 * PAGE), open(NAME, 2 * PAGE));
    let is_shared = first.is_some_and(|(_, pages)| pages == 2) && first == second;
    let has_limit = open(b"/too-large", MOST_BYTES + 1).is_none();
    let result = if is_shared && has_limit && unlink(NAME).is_some() { "ok" } else { "FAIL" };
    log!("[ {result} ] shared memory: a name leads to the same frames, up to the largest size");
}

export! {
    fn shm_max_bytes() -> u64 { MOST_BYTES }
    fn shm_selftest() { test() }
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let all = ALL.lock();
    writeln!(out, "  NAME                  KiB")?;
    for block in all.iter().flatten() {
        let padding = 20usize.saturating_sub(block.name.as_bytes().len());
        writeln!(out, "  {}{:padding$}{}", block.name, "", block.frames.len() as u64 * PAGE / 1024)?;
    }
    if all.iter().all(Option::is_none) {
        writeln!(out, "  (none -- shm_open a name to create one)")?;
    }
    Ok(())
}

export! {
    unsafe fn shm_get(name: *const c_char, size: u64, frames: *mut *mut u64, pages: *mut c_int) -> c_int {
        let Some((addresses, count)) = open(bytes(name), size) else { return -1 };
        frames.write(addresses);
        pages.write(count as c_int);
        0
    }
    unsafe fn shm_unlink(name: *const c_char) -> c_int { if unlink(bytes(name)).is_some() { 0 } else { -1 } }
}
