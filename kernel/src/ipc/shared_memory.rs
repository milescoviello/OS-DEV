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
}

static ALL: Lock<[Option<Block>; BLOCKS]> = Lock::new([const { None }; BLOCKS]);

impl Block {
    fn new(name: Name<NAME>, pages: usize) -> Option<Self> {
        let mut frames = Vec::new();
        frames.try_reserve_exact(pages).ok()?;
        for _ in 0..pages {
            frames.push(Frame::zeroed()?);
        }
        Some(Self { name, frames })
    }

    fn share(&self) -> Option<Vec<Frame>> {
        let mut shared = Vec::new();
        shared.try_reserve_exact(self.frames.len()).ok()?;
        for frame in &self.frames {
            shared.push(Frame::shared(frame.address())?);
        }
        Some(shared)
    }
}

pub fn open(name: &[u8], size: u64) -> Option<Vec<Frame>> {
    let name = Name::cut(name)?;
    let pages = size.div_ceil(PAGE).max(1);
    if pages > MOST_PAGES {
        return None;
    }
    let mut all = ALL.lock();
    let known = all.iter().flatten().find(|block| block.name == name);
    if let Some(known) = known {
        return known.share();
    }
    let slot = all.iter_mut().find(|slot| slot.is_none())?;
    slot.insert(Block::new(name, pages as usize)?).share()
}

pub fn unlink(name: &[u8]) -> Option<()> {
    let name = Name::cut(name)?;
    ALL.lock().iter_mut().find(|slot| slot.as_ref().is_some_and(|slot| slot.name == name))?.take()?;
    Some(())
}

fn test() {
    const NAME: &[u8] = b"/check";
    let (first, second) = (open(NAME, 2 * PAGE), open(NAME, 2 * PAGE));
    let is_shared = first.zip(second).is_some_and(|(first, second)| {
        first.len() == 2 && first.iter().map(Frame::address).eq(second.iter().map(Frame::address))
    });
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
    unsafe fn shm_unlink(name: *const c_char) -> c_int { if unlink(bytes(name)).is_some() { 0 } else { -1 } }
}
