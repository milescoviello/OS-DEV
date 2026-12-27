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
const FRAMES_AT_ONCE: usize = 512;

static IS_PLAYING: AtomicBool = AtomicBool::new(false);
static IS_RECORDING: AtomicBool = AtomicBool::new(false);

pub struct Sound {
    part_bytes: AtomicUsize,
    parts: AtomicUsize,
    plays: bool,
    records: bool,
}

impl Sound {
    pub fn open(may_read: bool, may_write: bool) -> Option<Self> {
        audio::is_there().then_some(())?;
        let mut sound = Self {
            part_bytes: AtomicUsize::new(PART_BYTES),
            parts: AtomicUsize::new(PARTS),
            plays: false,
            records: false,
        };
        sound.plays = may_write && !IS_PLAYING.swap(true, AcqRel);
        sound.records = may_read && audio::can_record() && !IS_RECORDING.swap(true, AcqRel);
        let is_enough = if may_write { sound.plays } else { sound.records };
        is_enough.then_some(sound)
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
        if self.records {
            audio::stop_recording();
            IS_RECORDING.store(false, Release);
        }
        if self.plays {
            IS_PLAYING.store(false, Release);
        }
    }
}

fn frames(bytes: &[u8]) -> impl Iterator<Item = Frame> {
    let sample = |[low, high]: [u8; 2]| i16::from_le_bytes([low, high]);
    bytes.as_chunks::<FRAME_BYTES>().0.iter().map(move |&[a, b, c, d]| [sample([a, b]), sample([c, d])])
}

impl File for Sound {
    fn read(&self, _: Caller, out: &mut [u8]) -> Step {
        if !self.records {
            return FAILED;
        }
        let mut frames = [Frame::default(); FRAMES_AT_ONCE];
        let wanted = frames.len().min(out.len() / FRAME_BYTES);
        let Some(count) = audio::record(&mut frames[..wanted]) else { return FAILED };
        if count == 0 && wanted != 0 {
            return Step::LookAgain { after_ms: LOOK_AGAIN_MS };
        }
        let samples = frames[..count].as_flattened().iter().flat_map(|sample| sample.to_le_bytes());
        out.iter_mut().zip(samples).for_each(|(place, byte)| *place = byte);
        Step::Done(Ok(count * FRAME_BYTES))
    }

    /// A program can wait for sound before its first read, so the microphone has to run by then.
    fn can_read(&self, _: Process) -> bool {
        self.records
            && audio::record(&mut []).is_some()
            && audio::recorded() * FRAME_BYTES >= self.part_bytes.load(Relaxed)
    }

    fn write(&self, _: Caller, data: &[u8]) -> Step {
        if !self.plays || !data.len().is_multiple_of(FRAME_BYTES) {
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
        self.plays && self.room() >= self.part_bytes.load(Relaxed)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "sound output")
    }
}
