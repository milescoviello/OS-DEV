mod ac97;
mod hda;
mod recorder;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::c_int;

use codec::wav;
use recorder::Recorder;

use crate::lock::Lock;
use crate::shared::Buffer;
use crate::{log, task, timer};

pub const FRAMES_PER_SECOND: u32 = 48_000;
pub const MOST_WAITING: usize = FRAMES_PER_SECOND as usize - 1;
const PAGE: usize = 4096;
const PAGES: usize = 32;
const PAGES_AHEAD: usize = 4;
/// A card reads up to 50 ms before it plays, and what it has not played is lost when it stops.
const PAGES_TO_THE_SPEAKER: usize = 3;
const FRAMES_PER_PAGE: usize = PAGE / size_of::<Frame>();
const FRAMES_AT_ONCE: usize = 256;
const LOOK_AGAIN_MS: u64 = 10;
const LONGEST_END_MS: u64 = 2000;

const TICKS_BETWEEN_LOOKS_AT_JACKS: u32 = 50;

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

struct Music {
    frames: Vec<Frame>,
    played: usize,
}

struct Player {
    device: Device,
    pages: Buffer,
    has_sound: [bool; PAGES],
    next: usize,
    playing: usize,
    silent_pages: usize,
    is_running: bool,
    waiting: VecDeque<Frame>,
    music: Option<Music>,
    recorder: Recorder,
    ticks: u32,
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

    fn page_playing(&self) -> usize {
        match self {
            Self::Hda(device) => device.page_playing(),
            Self::Ac97(device) => device.page_playing(),
        }
    }
}

impl Player {
    fn silence(&mut self, page: usize) {
        (0..FRAMES_PER_PAGE).for_each(|at| self.pages.write(page * PAGE + at * size_of::<Frame>(), 0u32));
        self.has_sound[page] = false;
    }

    fn fill_next_page(&mut self) {
        for at in 0..FRAMES_PER_PAGE.min(self.waiting.len()) {
            let [left, right] =
                self.waiting.pop_front().unwrap_or_default().map(|sample| u32::from(sample.cast_unsigned()));
            self.pages.write(self.next * PAGE + at * size_of::<Frame>(), left | right << 16);
        }
        self.has_sound[self.next] = true;
        self.next = (self.next + 1) % PAGES;
    }

    /// What is written now is heard after the pages that are filled already, so only a few are. A page that is not full
    /// makes a gap, so it goes only when nothing else is left to play.
    fn fill(&mut self) {
        while !self.waiting.is_empty() {
            let ahead = (self.next + PAGES - self.playing) % PAGES;
            if ahead > PAGES_AHEAD || self.waiting.len() < FRAMES_PER_PAGE && ahead > 1 {
                return;
            }
            self.fill_next_page();
        }
    }

    fn is_silent(&self) -> bool {
        let is_over = !self.is_running || self.silent_pages >= PAGES_TO_THE_SPEAKER;
        self.waiting.is_empty() && !self.has_sound.contains(&true) && is_over
    }

    fn start(&mut self) {
        if !self.is_running && !self.waiting.is_empty() {
            (0..PAGES).for_each(|page| self.silence(page));
            (self.playing, self.next, self.silent_pages) = (0, 1, 0);
            self.fill();
            self.device.start();
            self.is_running = true;
        }
    }

    fn start_with_a_page(&mut self) {
        if self.waiting.len() >= FRAMES_PER_PAGE {
            self.start();
        }
    }

    fn stop(&mut self) {
        self.device.stop();
        self.is_running = false;
    }

    fn add(&mut self, frames: &[Frame]) -> usize {
        if self.waiting.capacity() == 0 && self.waiting.try_reserve_exact(MOST_WAITING).is_err() {
            return 0;
        }
        let count = frames.len().min(MOST_WAITING - self.waiting.len());
        self.waiting.extend(&frames[..count]);
        count
    }

    fn feed_music(&mut self) {
        let Some(mut music) = self.music.take() else { return };
        music.played += self.add(&music.frames[music.played..]);
        self.music = Some(music);
    }

    fn work(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        if let Device::Hda(device) = &mut self.device {
            self.recorder.follow(device);
            if self.ticks.is_multiple_of(TICKS_BETWEEN_LOOKS_AT_JACKS) {
                device.look_at_jacks();
            }
        }
        self.feed_music();
        if !self.is_running {
            return self.start();
        }
        let playing = self.device.page_playing();
        while self.playing != playing {
            self.silent_pages = if self.has_sound[self.playing] { 0 } else { self.silent_pages + 1 };
            self.silence(self.playing);
            self.playing = (self.playing + 1) % PAGES;
            if self.next == self.playing {
                self.next = (self.next + 1) % PAGES;
            }
        }
        self.fill();
        if self.is_silent() {
            self.stop();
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
        let count = with(|player| player.add(&copy[..part.len()])).unwrap_or(0);
        written += count;
        if count < part.len() {
            break;
        }
    }
    with(Player::start_with_a_page);
    written
}

/// All of them before the player goes on, so that it never sees a part.
pub fn write_together(frames: &[Frame]) -> usize {
    with(|player| {
        let written = player.add(frames);
        player.start_with_a_page();
        written
    })
    .unwrap_or(0)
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
    while with(|player| !player.is_silent())? && timer::ms() < end {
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
        player.start();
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
    with(|player| MOST_WAITING - player.waiting.len()).unwrap_or(0) as c_int
}

pub fn waiting() -> usize {
    with(|player| player.waiting.len()).unwrap_or(0)
}

pub fn is_silent() -> bool {
    with(|player| player.is_silent()).unwrap_or(true)
}

pub fn drop_waiting() {
    with(|player| player.waiting.clear());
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
    let player = Buffer::new(PAGES * PAGE).zip(Buffer::new(PAGES * PAGE)).and_then(|(pages, recorded)| {
        Some(Player {
            device: Device::find(&pages, &recorded)?,
            recorder: Recorder::new(recorded),
            ticks: 0,
            pages,
            has_sound: [false; PAGES],
            next: 0,
            playing: 0,
            silent_pages: 0,
            is_running: false,
            waiting: VecDeque::new(),
            music: None,
        })
    });
    *PLAYER.lock() = player;
}

pub fn name() -> &'static str {
    with(|player| player.device.name()).unwrap_or("none")
}

pub fn tick() {
    with(Player::work);
}
