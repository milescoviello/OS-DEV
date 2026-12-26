use alloc::vec::Vec;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

use super::kinds::{Caller, FAILED, File, Step};
use crate::audio::{self, Frame};
use crate::processes::Process;

pub const FRAME_BYTES: usize = size_of::<Frame>();
const PART_BYTES: usize = 4096;
const PARTS: usize = 4;
const LOOK_AGAIN_MS: u64 = 5;

/// The output plays the sound of one program at a time.
static IS_IN_USE: AtomicBool = AtomicBool::new(false);

pub struct Sound {
    part_bytes: AtomicUsize,
    parts: AtomicUsize,
}

impl Sound {
    pub fn open() -> Option<Self> {
        audio::is_there().then_some(())?;
        let is_free = !IS_IN_USE.swap(true, AcqRel);
        is_free.then(|| Self { part_bytes: AtomicUsize::new(PART_BYTES), parts: AtomicUsize::new(PARTS) })
    }

    pub fn parts(&self) -> (usize, usize) {
        (self.part_bytes.load(Relaxed), self.parts.load(Relaxed))
    }

    /// With more than the player keeps, a write would take nothing instead of waiting.
    pub fn set_parts(&self, bytes: usize, count: usize) -> usize {
        let count = count.min(audio::MOST_WAITING * FRAME_BYTES / bytes);
        self.part_bytes.store(bytes, Relaxed);
        self.parts.store(count, Relaxed);
        count
    }

    pub fn room(&self) -> usize {
        let (bytes, count) = self.parts();
        (bytes * count).saturating_sub(audio::waiting() * FRAME_BYTES)
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        IS_IN_USE.store(false, Release);
    }
}

fn frames(bytes: &[u8]) -> impl Iterator<Item = Frame> {
    let sample = |[low, high]: [u8; 2]| i16::from_le_bytes([low, high]);
    bytes.as_chunks::<FRAME_BYTES>().0.iter().map(move |&[a, b, c, d]| [sample([a, b]), sample([c, d])])
}

impl File for Sound {
    fn write(&self, _: Caller, data: &[u8]) -> Step {
        if !data.len().is_multiple_of(FRAME_BYTES) {
            return FAILED;
        }
        let part = &data[..data.len().min(self.room() / FRAME_BYTES * FRAME_BYTES)];
        if part.is_empty() && !data.is_empty() {
            return Step::LookAgain { after_ms: LOOK_AGAIN_MS };
        }
        let mut copy = Vec::new();
        if copy.try_reserve_exact(part.len() / FRAME_BYTES).is_err() {
            return FAILED;
        }
        copy.extend(frames(part));
        let written = audio::write_together(&copy) * FRAME_BYTES;
        Step::Done(Ok(written))
    }

    fn can_write(&self, _: Process) -> bool {
        self.room() >= self.part_bytes.load(Relaxed)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "sound output")
    }
}
