mod ac97;
mod hda;

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};

use capi::export;
use capi::memory::bytes;
use codec::wav;

use crate::lock::Lock;
use crate::shared::Buffer;
use crate::{log, task, timer};

const FRAMES_PER_SECOND: u32 = 48_000;
const MOST_WAITING: usize = FRAMES_PER_SECOND as usize - 1;
const PAGE: usize = 4096;
const PAGES: usize = 32;
const FRAMES_PER_PAGE: usize = PAGE / size_of::<Frame>();
const FRAMES_AT_ONCE: usize = 256;
const LOOK_AGAIN_MS: u64 = 10;
const LONGEST_END_MS: u64 = 2000;

type Frame = [i16; 2];

enum Device {
    Hda(hda::Device),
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
    is_running: bool,
    waiting: VecDeque<Frame>,
    music: Option<Music>,
}

static PLAYER: Lock<Option<Player>> = Lock::new(None);

impl Device {
    fn find(pages: &Buffer) -> Option<Self> {
        hda::Device::find(pages).map(Self::Hda).or_else(|| ac97::Device::find(pages).map(Self::Ac97))
    }

    fn name(&self) -> &'static CStr {
        match self {
            Self::Hda(_) => c"hda",
            Self::Ac97(_) => c"ac97",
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
    fn fill_next_page(&mut self) {
        self.has_sound[self.next] = !self.waiting.is_empty();
        for at in 0..FRAMES_PER_PAGE {
            let [left, right] =
                self.waiting.pop_front().unwrap_or_default().map(|sample| u32::from(sample.cast_unsigned()));
            self.pages.write(self.next * PAGE + at * size_of::<Frame>(), left | right << 16);
        }
        self.next = (self.next + 1) % PAGES;
    }

    fn is_silent(&self) -> bool {
        self.waiting.is_empty() && !self.has_sound.contains(&true)
    }

    fn start(&mut self) {
        if !self.is_running {
            self.next = 0;
            (0..PAGES).for_each(|_| self.fill_next_page());
            self.device.start();
            self.is_running = true;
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
        self.feed_music();
        if !self.is_running {
            return;
        }
        let playing = self.device.page_playing();
        while self.next != playing {
            self.fill_next_page();
        }
        if self.is_silent() {
            self.stop();
        }
    }
}

fn with<T>(run: impl FnOnce(&mut Player) -> T) -> Option<T> {
    PLAYER.lock().as_mut().map(run)
}

/// In small copies: reading a program's memory can need the disk, which must not happen with the player locked.
fn write(frames: &[Frame]) -> usize {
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
    with(Player::start);
    written
}

fn play(mut frames: &[Frame]) -> Option<()> {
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

fn play_music(file: &[u8]) -> Option<()> {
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

fn play_file(file: &[u8]) -> Option<()> {
    with(|_| ())?;
    play(&decode(file)?)
}

fn self_test() {
    const FRAMES: usize = 9600;
    const PERIOD: usize = 109;
    const MOVE_MS: u64 = 50;
    const REST_MS: u64 = 150;
    let mut tone = Vec::new();
    if with(|player| matches!(player.device, Device::Hda(_))) != Some(true) || tone.try_reserve_exact(FRAMES).is_err() {
        return;
    }
    tone.extend((0..FRAMES).map(|frame| {
        let at = frame % PERIOD;
        let height = if at < PERIOD / 2 { at } else { PERIOD - at };
        [(height as i16 - PERIOD as i16 / 4) * 400; 2]
    }));
    let queued = write(&tone);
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

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

export! {
    fn audio_init() -> c_int {
        let player = Buffer::new(PAGES * PAGE).and_then(|pages| {
            Some(Player {
                device: Device::find(&pages)?,
                pages,
                has_sound: [false; PAGES],
                next: 0,
                is_running: false,
                waiting: VecDeque::new(),
                music: None,
            })
        });
        let result = status(player.as_ref().map(|_| ()));
        *PLAYER.lock() = player;
        result
    }
    fn audio_name() -> *const c_char { with(|player| player.device.name()).unwrap_or(c"none").as_ptr() }
    fn audio_stream_avail() -> c_int { with(|player| MOST_WAITING - player.waiting.len()).unwrap_or(0) as c_int }
    fn audio_stop_bg() { let _stopped = with(|player| player.music.take()); }
    fn audio_selftest() { self_test() }
}

/// # Safety
/// `start` points to `count` pairs of samples that nobody changes for `'a`.
unsafe fn frames<'a>(start: *const i16, count: c_int) -> &'a [Frame] {
    let start = start.cast::<Frame>();
    match usize::try_from(count) {
        // SAFETY: passed on to the caller, and the place is checked.
        Ok(count @ 1..) if start.is_aligned() => unsafe { core::slice::from_raw_parts(start, count) },
        _ => &[],
    }
}

export! {
    unsafe fn audio_play(start: *const i16, count: c_int) { play(frames(start, count)); }
    unsafe fn audio_stream_write(start: *const i16, count: c_int) -> c_int { write(frames(start, count)) as c_int }
    unsafe fn audio_play_wav(file: *const u8, len: c_int) -> c_int { status(play_file(bytes(file.cast(), len))) }
    unsafe fn audio_play_wav_bg(file: *const u8, len: c_int) -> c_int { status(play_music(bytes(file.cast(), len))) }
}

pub fn tick() {
    with(Player::work);
}
