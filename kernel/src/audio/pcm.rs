use alloc::vec::Vec;

use super::Frame;
#[cfg(not(test))]
use crate::memory::window;
use crate::memory::{PAGE, frames};
use crate::timer;

const FRAME_BYTES: u64 = size_of::<Frame>() as u64;

/// The numbers are those of ALSA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    Setup = 1,
    Prepared,
    Running,
    Late,
    Draining,
    Paused,
}

/// The player takes sound before the card needs it, so a program is late only when the card has read all it had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chance {
    More,
    Last,
    Gone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub least_available: u64,
    pub starts_at: u64,
    pub stops_at: u64,
}

/// Programs have it mapped and write to it at any time.
#[cfg(not(test))]
struct Ring(Vec<frames::Frame>);

#[cfg(test)]
struct Ring(Vec<u32>);

#[cfg(not(test))]
impl Ring {
    fn new(frame_count: u64) -> Option<Self> {
        let count = (frame_count * FRAME_BYTES).div_ceil(PAGE) as usize;
        let mut pages = Vec::new();
        pages.try_reserve_exact(count).ok()?;
        for _ in 0..count {
            pages.push(frames::Frame::zeroed()?);
        }
        Some(Self(pages))
    }

    fn page(&self, index: usize) -> Option<frames::Frame> {
        frames::Frame::shared(self.0.get(index)?.address())
    }

    fn place(&self, at: u64) -> *mut u32 {
        let offset = at * FRAME_BYTES;
        let page = &self.0[(offset / PAGE) as usize];
        window::<u32>(page.address()).wrapping_add((offset % PAGE / FRAME_BYTES) as usize)
    }

    fn read(&self, at: u64) -> u32 {
        // SAFETY: the page belongs to this ring, and every value is valid.
        unsafe { self.place(at).read_volatile() }
    }

    fn write(&mut self, at: u64, value: u32) {
        // SAFETY: as above.
        unsafe { self.place(at).write_volatile(value) }
    }
}

#[cfg(test)]
impl Ring {
    fn new(frame_count: u64) -> Option<Self> {
        Some(Self(vec![0; ((frame_count * FRAME_BYTES).next_multiple_of(PAGE) / FRAME_BYTES) as usize]))
    }

    fn page(&self, _: usize) -> Option<frames::Frame> {
        None
    }

    fn read(&self, at: u64) -> u32 {
        self.0[at as usize]
    }

    fn write(&mut self, at: u64, value: u32) {
        self.0[at as usize] = value;
    }
}

/// `card` and `program` are where the two are. Both go on up to `end`, a multiple of the ring, before they start again.
pub struct Pcm {
    ring: Ring,
    len: u64,
    end: u64,
    records: bool,
    state: State,
    card: u64,
    program: u64,
    limits: Limits,
    started_ns: u64,
}

const fn word([left, right]: Frame) -> u32 {
    left.cast_unsigned() as u32 | (right.cast_unsigned() as u32) << 16
}

const fn frame(word: u32) -> Frame {
    [(word as u16).cast_signed(), ((word >> 16) as u16).cast_signed()]
}

impl Pcm {
    pub fn new(len: u64, records: bool) -> Option<Self> {
        let mut end = len;
        while end <= (i64::MAX as u64 - len) / 2 {
            end *= 2;
        }
        let limits = Limits { least_available: len / 2, starts_at: 1, stops_at: len };
        let ring = Ring::new(len)?;
        Some(Self { ring, len, end, records, state: State::Prepared, card: 0, program: 0, limits, started_ns: 0 })
    }

    pub fn page(&self, index: u64) -> Option<frames::Frame> {
        self.ring.page(index as usize)
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn end(&self) -> u64 {
        self.end
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn card(&self) -> u64 {
        self.card
    }

    pub fn program(&self) -> u64 {
        self.program
    }

    pub fn limits(&mut self) -> &mut Limits {
        &mut self.limits
    }

    pub fn started_ns(&self) -> u64 {
        self.started_ns
    }

    pub fn set_program(&mut self, at: u64) -> Option<()> {
        (at < self.end).then(|| self.program = at)
    }

    fn after(&self, at: u64, count: u64) -> u64 {
        (at + count) % self.end
    }

    pub fn available(&self) -> u64 {
        let between = |from: u64, to: u64| (to + self.end - from) % self.end;
        if self.records {
            between(self.program, self.card)
        } else {
            between(self.program, self.after(self.card, self.len))
        }
    }

    /// The program can be behind the card if nothing makes it stop then.
    fn queued(&self) -> u64 {
        self.len.saturating_sub(self.available())
    }

    fn never_stops(&self) -> bool {
        self.limits.stops_at >= self.end
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, State::Running | State::Draining)
    }

    pub fn is_playing(&self) -> bool {
        self.is_running() && !self.records
    }

    pub fn records(&self) -> bool {
        self.records
    }

    pub fn ready_to_play(&self) -> usize {
        if self.is_playing() { self.queued() as usize } else { 0 }
    }

    pub fn play(&mut self, count: usize, chance: Chance, mut add: impl FnMut(usize, Frame)) -> usize {
        if !self.is_playing() {
            return 0;
        }
        let ready = self.ready_to_play().min(count);
        for at in 0..ready {
            add(at, frame(self.ring.read(self.after(self.card, at as u64) % self.len)));
        }
        let goes_on = self.never_stops() && self.state == State::Running;
        self.card = self.after(self.card, if goes_on && chance != Chance::More { count } else { ready } as u64);
        if ready == 0 && chance == Chance::Gone && !goes_on {
            self.state = if self.state == State::Draining { State::Setup } else { State::Late };
        }
        ready
    }

    pub fn record(&mut self, frames: &[Frame]) {
        if !self.records || self.state != State::Running {
            return;
        }
        for (at, &frame) in frames.iter().enumerate() {
            self.ring.write(self.after(self.card, at as u64) % self.len, word(frame));
        }
        self.card = self.after(self.card, frames.len() as u64);
        if self.available() >= self.limits.stops_at {
            self.state = State::Late;
        }
    }

    pub fn write(&mut self, frames: &[Frame]) -> usize {
        let count = frames.len().min(self.available().min(self.len) as usize);
        for (at, &frame) in frames[..count].iter().enumerate() {
            self.ring.write(self.after(self.program, at as u64) % self.len, word(frame));
        }
        self.program = self.after(self.program, count as u64);
        if self.state == State::Prepared && self.queued() >= self.limits.starts_at {
            self.start();
        }
        count
    }

    pub fn read(&mut self, frames: &mut [Frame]) -> usize {
        let count = frames.len().min(self.available().min(self.len) as usize);
        for (at, place) in frames[..count].iter_mut().enumerate() {
            *place = frame(self.ring.read(self.after(self.program, at as u64) % self.len));
        }
        self.program = self.after(self.program, count as u64);
        count
    }

    pub fn start(&mut self) -> Option<()> {
        (self.state == State::Prepared).then_some(())?;
        (self.state, self.started_ns) = (State::Running, timer::ns());
        Some(())
    }

    pub fn prepare(&mut self) {
        (self.state, self.card, self.program) = (State::Prepared, 0, 0);
    }

    pub fn drop_all(&mut self) {
        self.state = State::Setup;
        self.program = self.card;
    }

    pub fn drain(&mut self) {
        self.state = match self.state {
            State::Prepared | State::Running if !self.records && self.queued() > 0 => State::Draining,
            _ => State::Setup,
        };
    }

    pub fn pause(&mut self, pauses: bool) -> Option<()> {
        self.state = match (self.state, pauses) {
            (State::Running, true) => State::Paused,
            (State::Paused, false) => State::Running,
            _ => return None,
        };
        Some(())
    }

    pub fn go(&mut self, count: u64, is_back: bool) -> u64 {
        let (room, before) = if self.records {
            (self.available(), self.len - self.available().min(self.len))
        } else {
            (self.available().min(self.len), self.queued())
        };
        let count = count.min(if is_back { before } else { room });
        self.program =
            if is_back { self.after(self.program, self.end - count) } else { self.after(self.program, count) };
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(pcm: &mut Pcm, count: usize, chance: Chance) -> Vec<Frame> {
        let mut played = Vec::new();
        pcm.play(count, chance, |_, frame| played.push(frame));
        played
    }

    #[test]
    fn sound_goes_around_the_ring() {
        let mut pcm = Pcm::new(8, false).unwrap();
        pcm.limits().starts_at = 6;
        assert_eq!((pcm.write(&[[1, -1]; 5]), pcm.state(), pcm.available()), (5, State::Prepared, 3));
        assert_eq!((pcm.write(&[[2, -2]; 5]), pcm.state(), pcm.available()), (3, State::Running, 0));
        assert_eq!(play(&mut pcm, 6, Chance::More), [[1, -1], [1, -1], [1, -1], [1, -1], [1, -1], [2, -2]]);
        assert_eq!((pcm.write(&[[3, 3]; 2]), pcm.available(), pcm.go(9, true), pcm.available()), (2, 4, 4, 8));
        assert_eq!((pcm.go(4, false), play(&mut pcm, 4, Chance::More).len()), (4, 4));
    }

    #[test]
    fn a_program_that_is_late_stops_unless_it_asked_not_to() {
        let mut pcm = Pcm::new(8, false).unwrap();
        pcm.write(&[[1, 1]; 3]);
        assert_eq!((play(&mut pcm, 4, Chance::More).len(), pcm.state()), (3, State::Running));
        assert_eq!((play(&mut pcm, 4, Chance::Last).len(), pcm.state()), (0, State::Running));
        assert_eq!((play(&mut pcm, 4, Chance::Gone).len(), pcm.state()), (0, State::Late));
        pcm.prepare();
        pcm.limits().stops_at = pcm.end();
        pcm.write(&[[1, 1]; 3]);
        assert_eq!((play(&mut pcm, 4, Chance::Gone).len(), pcm.state(), pcm.available()), (3, State::Running, 9));
        pcm.write(&[[1, 1]; 8]);
        pcm.drain();
        assert_eq!((play(&mut pcm, 16, Chance::Gone).len(), pcm.state()), (7, State::Draining));
        assert_eq!((play(&mut pcm, 16, Chance::Gone).len(), pcm.state()), (0, State::Setup));
    }

    #[test]
    fn a_recording_waits_in_the_ring() {
        let mut pcm = Pcm::new(8, true).unwrap();
        pcm.start();
        pcm.record(&[[4, 5]; 6]);
        let mut frames = [[0; 2]; 4];
        assert_eq!((pcm.read(&mut frames), frames, pcm.available()), (4, [[4, 5]; 4], 2));
        pcm.record(&[[4, 5]; 6]);
        assert_eq!(pcm.state(), State::Late);
    }
}
