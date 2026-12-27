mod ac97;
mod hda;
pub mod pcm;
mod player;
mod recorder;
pub mod streams;
pub mod volume;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::c_int;

use codec::wav;
use player::{Music, Player};
use streams::{Id, OWN, Source};

use crate::lock::Lock;
use crate::shared::Buffer;
use crate::{log, task, timer};

pub const FRAMES_PER_SECOND: u32 = 48_000;
pub const MOST_WAITING: usize = FRAMES_PER_SECOND as usize - 1;
const PAGE: usize = 4096;
const PAGES: usize = 32;
const FRAMES_PER_PAGE: usize = PAGE / size_of::<Frame>();
const FRAMES_AT_ONCE: usize = 256;
const LOOK_AGAIN_MS: u64 = 10;
const LONGEST_END_MS: u64 = 2000;

pub type Frame = [i16; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Out,
    In,
}

enum Device {
    Hda(Box<hda::Device>),
    Ac97(ac97::Device),
}

static PLAYER: Lock<Option<Player>> = Lock::new(None);

impl Device {
    fn find(pages: &Buffer, recorded: &Buffer) -> Option<Self> {
        hda::Device::find(pages, recorded)
            .map(|device| Self::Hda(Box::new(device)))
            .or_else(|| ac97::Device::find(pages).map(Self::Ac97))
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Hda(_) => "hda",
            Self::Ac97(_) => "ac97",
        }
    }

    fn start(&self) {
        match self {
            Self::Hda(device) => device.start(),
            Self::Ac97(device) => device.start(),
        }
    }

    fn stop(&self) {
        match self {
            Self::Hda(device) => device.stop(),
            Self::Ac97(device) => device.stop(),
        }
    }

    fn frame_playing(&self) -> usize {
        match self {
            Self::Hda(device) => device.frame_playing(),
            Self::Ac97(device) => device.frame_playing(),
        }
    }
}

fn with<T>(run: impl FnOnce(&mut Player) -> T) -> Option<T> {
    PLAYER.lock().as_mut().map(run)
}

/// In small copies: reading a program's memory can need the disk, which must not happen with the player locked.
pub fn write(frames: &[Frame]) -> usize {
    let mut written = 0;
    for part in frames.chunks(FRAMES_AT_ONCE) {
        let mut copy = [[0; 2]; FRAMES_AT_ONCE];
        copy[..part.len()].copy_from_slice(part);
        let count = with(|player| player.streams.write(OWN, &copy[..part.len()])).unwrap_or(0);
        written += count;
        if count < part.len() {
            break;
        }
    }
    written
}

pub fn open(source: Source) -> Option<Id> {
    with(|player| player.streams.add(source))?
}

pub fn close(id: Id) {
    with(|player| player.streams.leave(id));
}

/// All of them before the player goes on, so that it never sees a part.
pub fn write_together(id: Id, frames: &[Frame]) -> usize {
    with(|player| player.streams.write(id, frames)).unwrap_or(0)
}

pub fn on_pcm<T>(id: Id, run: impl FnOnce(&mut pcm::Pcm) -> T) -> Option<T> {
    with(|player| player.streams.pcm(id).map(run))?
}

pub fn frames_on_the_way() -> u64 {
    with(|player| player.frames_on_the_way()).unwrap_or(0)
}

pub fn play(mut frames: &[Frame]) -> Option<()> {
    with(|_| ())?;
    while !frames.is_empty() {
        let written = write(frames);
        frames = &frames[written..];
        if written == 0 {
            task::sleep_ms(LOOK_AGAIN_MS);
        }
    }
    let end = timer::ms() + LONGEST_END_MS;
    while with(|player| !player.is_over(OWN))? && timer::ms() < end {
        task::sleep_ms(LOOK_AGAIN_MS);
    }
    Some(())
}

fn decode(file: &[u8]) -> Option<Vec<Frame>> {
    let sound = wav::parse(file)?;
    let frames = sound.frames_at(FRAMES_PER_SECOND, file);
    let mut decoded = Vec::new();
    decoded.try_reserve_exact(frames.size_hint().0).ok()?;
    decoded.extend(frames);
    (!decoded.is_empty()).then_some(decoded)
}

pub fn play_music(file: &[u8]) -> Option<()> {
    with(|_| ())?;
    let music = Music { frames: decode(file)?, played: 0 };
    let before = with(|player| {
        let before = player.music.replace(music);
        player.feed_music();
        before
    });
    drop(before);
    Some(())
}

pub fn play_file(file: &[u8]) -> Option<()> {
    with(|_| ())?;
    play(&decode(file)?)
}

pub fn self_test() {
    const FRAMES: usize = 9600;
    const MOVE_MS: u64 = 50;
    const REST_MS: u64 = 150;
    let mut silence = Vec::new();
    if with(|player| matches!(player.device, Device::Hda(_))) != Some(true)
        || silence.try_reserve_exact(FRAMES).is_err()
    {
        return;
    }
    silence.resize(FRAMES, Frame::default());
    let queued = write(&silence);
    let state = || with(|player| if let Device::Hda(device) = &player.device { device.state() } else { (0, 0) });
    let (control, before) = state().unwrap_or_default();
    task::sleep_ms(MOVE_MS);
    let (_, after) = state().unwrap_or_default();
    let result = if after == before { "STALLED" } else { "DMA ADVANCING" };
    log!(
        "[hda] selftest: queued={queued} CTL={control:x} RUN={} LPIB {before} -> {after} : {result}",
        control >> 1 & 1
    );
    task::sleep_ms(REST_MS);
    with(Player::stop);
}

pub fn audio_stream_avail() -> c_int {
    with(|player| MOST_WAITING - player.streams.waiting(OWN)).unwrap_or(0) as c_int
}

pub fn waiting(id: Id) -> usize {
    with(|player| player.streams.waiting(id)).unwrap_or(0)
}

pub fn is_over(id: Id) -> bool {
    with(|player| player.is_over(id)).unwrap_or(true)
}

pub fn drop_waiting(id: Id) {
    with(|player| player.streams.clear(id));
}

pub fn is_there() -> bool {
    with(|_| ()).is_some()
}

pub fn can_record() -> bool {
    with(|player| matches!(&player.device, Device::Hda(device) if device.can_record())).unwrap_or(false)
}

pub fn record(out: &mut [Frame]) -> Option<usize> {
    with(|player| match &player.device {
        Device::Hda(device) => player.recorder.take(device, out),
        Device::Ac97(_) => None,
    })?
}

pub fn recorded() -> usize {
    with(|player| player.recorder.waiting()).unwrap_or(0)
}

pub fn stop_recording() {
    with(|player| {
        if let Device::Hda(device) = &player.device {
            player.recorder.stop(device);
        }
    });
}

pub fn audio_stop_bg() {
    let _stopped = with(|player| player.music.take());
}

pub fn start() {
    let buffers = Buffer::new(PAGES * PAGE).zip(Buffer::new(PAGES * PAGE));
    let player = buffers.and_then(|(pages, recorded)| {
        let device = Device::find(&pages, &recorded)?;
        Some(Player::new(device, pages, recorded))
    });
    *PLAYER.lock() = player;
}

pub fn name() -> &'static str {
    with(|player| player.device.name()).unwrap_or("none")
}

pub fn tick() {
    with(Player::work);
}
