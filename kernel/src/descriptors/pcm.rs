use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::kinds::{Caller, FAILED, File, Refusal, Step};
use super::sound::Recording;
use crate::audio::pcm::{Pcm, State};
use crate::audio::streams::{Id, Source};
use crate::audio::{self, Frame};
use crate::lock::Lock;
use crate::memory::frames;
use crate::processes::Process;

const FRAME_BYTES: usize = size_of::<Frame>();
const FRAMES_AT_ONCE: usize = 256;
const LOOK_AGAIN_MS: u64 = 5;

/// One opening of an ALSA device. It has a stream only while a program has chosen the size of the buffer.
pub struct Device {
    stream: Lock<Option<Id>>,
    recording: Option<Recording>,
    clock: AtomicU32,
}

pub struct Mixer;

impl Device {
    pub fn open(records: bool) -> Option<Self> {
        audio::is_there().then_some(())?;
        let recording = if records { Some(Recording::start()?) } else { None };
        Some(Self { stream: Lock::new(None), recording, clock: AtomicU32::new(0) })
    }

    pub fn records(&self) -> bool {
        self.recording.is_some()
    }

    pub fn clock(&self) -> u32 {
        self.clock.load(Relaxed)
    }

    pub fn set_clock(&self, clock: u32) {
        self.clock.store(clock, Relaxed);
    }

    pub fn set_up(&self, len: u64) -> Option<()> {
        self.give_back();
        let id = audio::open(Source::Pcm(Pcm::new(len, self.records())?))?;
        *self.stream.lock() = Some(id);
        Some(())
    }

    pub fn give_back(&self) {
        let before = self.stream.lock().take();
        if let Some(id) = before {
            audio::on_pcm(id, Pcm::drop_all);
            audio::close(id);
        }
    }

    pub fn on<T>(&self, run: impl FnOnce(&mut Pcm) -> T) -> Option<T> {
        let id = (*self.stream.lock())?;
        audio::on_pcm(id, run)
    }

    pub fn page(&self, index: u64) -> Option<frames::Frame> {
        self.on(|pcm| pcm.page(index))?
    }

    pub fn play(&self, data: &[u8]) -> Step {
        let mut done = 0;
        for part in data.chunks(FRAMES_AT_ONCE * FRAME_BYTES) {
            let mut frames = [Frame::default(); FRAMES_AT_ONCE];
            let count = part.len() / FRAME_BYTES;
            frames.iter_mut().zip(super::sound::frames(part)).for_each(|(place, frame)| *place = frame);
            let written = self.on(|pcm| can_go_on(pcm.state()).then(|| pcm.write(&frames[..count])));
            match written.flatten() {
                Some(written) => done += written * FRAME_BYTES,
                None if done == 0 => return Step::Done(Err(Refusal::PeerIsGone)),
                None => break,
            }
            if written.flatten() < Some(count) {
                break;
            }
        }
        step_of(done, data.len())
    }

    pub fn record(&self, out: &mut [u8]) -> Step {
        let mut done = 0;
        while out.len() - done >= FRAME_BYTES {
            let mut frames = [Frame::default(); FRAMES_AT_ONCE];
            let wanted = ((out.len() - done) / FRAME_BYTES).min(FRAMES_AT_ONCE);
            let read = self.on(|pcm| {
                _ = pcm.start();
                can_go_on(pcm.state()).then(|| pcm.read(&mut frames[..wanted]))
            });
            let count = match read.flatten() {
                Some(0) => break,
                Some(count) => count,
                None if done == 0 => return Step::Done(Err(Refusal::PeerIsGone)),
                None => break,
            };
            let samples = frames[..count].as_flattened().iter().flat_map(|sample| sample.to_le_bytes());
            out[done..].iter_mut().zip(samples).for_each(|(place, byte)| *place = byte);
            done += count * FRAME_BYTES;
        }
        step_of(done, out.len())
    }

    fn is_ready(&self) -> bool {
        self.on(|pcm| pcm.available() >= pcm.limits().least_available || pcm.state() == State::Late).unwrap_or(false)
    }
}

const fn can_go_on(state: State) -> bool {
    matches!(state, State::Prepared | State::Running | State::Paused | State::Draining)
}

fn step_of(done: usize, wanted: usize) -> Step {
    if done == 0 && wanted >= FRAME_BYTES { Step::LookAgain { after_ms: LOOK_AGAIN_MS } } else { Step::Done(Ok(done)) }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.give_back();
    }
}

impl File for Device {
    fn read(&self, _: Caller, out: &mut [u8]) -> Step {
        if self.records() { self.record(out) } else { FAILED }
    }

    fn write(&self, _: Caller, data: &[u8]) -> Step {
        if self.records() { FAILED } else { self.play(data) }
    }

    fn can_read(&self, _: Process) -> bool {
        self.records() && self.is_ready()
    }

    fn can_write(&self, _: Process) -> bool {
        !self.records() && self.is_ready()
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "sound {}", if self.records() { "input" } else { "output" })
    }
}

impl File for Mixer {
    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "sound mixer")
    }
}
