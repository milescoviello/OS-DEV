use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};

use super::kinds::{Caller, FAILED, File, Step};
use crate::audio::streams::{Id, Source};
use crate::audio::{self, Frame};
use crate::processes::Process;

pub const FRAME_BYTES: usize = size_of::<Frame>();
const PART_BYTES: usize = 4096;
const PARTS: usize = 4;
const LOOK_AGAIN_MS: u64 = 5;
const FRAMES_AT_ONCE: usize = 512;

static IS_RECORDING: AtomicBool = AtomicBool::new(false);

pub struct Sound {
    part_bytes: AtomicUsize,
    parts: AtomicUsize,
    stream: Option<Id>,
    records: Option<Recording>,
}

/// There is one microphone, and what one program takes from it is gone for the others.
pub struct Recording;

impl Recording {
    pub fn start() -> Option<Self> {
        (audio::can_record() && !IS_RECORDING.swap(true, AcqRel)).then_some(Self)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        audio::stop_recording();
        IS_RECORDING.store(false, Release);
    }
}

impl Sound {
    pub fn open(may_read: bool, may_write: bool) -> Option<Self> {
        audio::is_there().then_some(())?;
        let stream = if may_write { Some(audio::open(Source::Queue(VecDeque::new()))?) } else { None };
        let sound = Self {
            part_bytes: AtomicUsize::new(PART_BYTES),
            parts: AtomicUsize::new(PARTS),
            stream,
            records: if may_read { Recording::start() } else { None },
        };
        (may_write || sound.records.is_some()).then_some(sound)
    }

    pub fn waiting(&self) -> usize {
        self.stream.map_or(0, audio::waiting) * FRAME_BYTES
    }

    pub fn is_over(&self) -> bool {
        self.stream.is_none_or(audio::is_over)
    }

    pub fn drop_waiting(&self) {
        if let Some(stream) = self.stream {
            audio::drop_waiting(stream);
        }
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
        (bytes * count).saturating_sub(self.waiting())
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(stream) = self.stream {
            audio::close(stream);
        }
    }
}

pub fn frames(bytes: &[u8]) -> impl Iterator<Item = Frame> {
    let sample = |[low, high]: [u8; 2]| i16::from_le_bytes([low, high]);
    bytes.as_chunks::<FRAME_BYTES>().0.iter().map(move |&[a, b, c, d]| [sample([a, b]), sample([c, d])])
}

impl File for Sound {
    fn read(&self, _: Caller, out: &mut [u8]) -> Step {
        if self.records.is_none() {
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
        self.records.is_some()
            && audio::record(&mut []).is_some()
            && audio::recorded() * FRAME_BYTES >= self.part_bytes.load(Relaxed)
    }

    fn write(&self, _: Caller, data: &[u8]) -> Step {
        let Some(stream) = self.stream.filter(|_| data.len().is_multiple_of(FRAME_BYTES)) else { return FAILED };
        let part = &data[..data.len().min(self.room() / FRAME_BYTES * FRAME_BYTES)];
        if part.is_empty() && !data.is_empty() {
            return Step::LookAgain { after_ms: LOOK_AGAIN_MS };
        }
        let mut copy = Vec::new();
        if copy.try_reserve_exact(part.len() / FRAME_BYTES).is_err() {
            return FAILED;
        }
        copy.extend(frames(part));
        let written = audio::write_together(stream, &copy) * FRAME_BYTES;
        Step::Done(Ok(written))
    }

    fn can_write(&self, _: Process) -> bool {
        self.stream.is_some() && self.room() >= self.part_bytes.load(Relaxed)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "sound output")
    }
}
