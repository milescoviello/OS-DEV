use alloc::collections::VecDeque;
use alloc::vec::Vec;

use super::pcm::{Chance, Pcm};
use super::{FRAMES_PER_PAGE, Frame, MOST_WAITING};

const MOST_STREAMS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id(u32);

pub const OWN: Id = Id(0);
pub const MUSIC: Id = Id(1);

pub enum Source {
    Queue(VecDeque<Frame>),
    Pcm(Pcm),
}

pub struct Stream {
    id: Id,
    source: Source,
    is_leaving: bool,
    end: u64,
}

pub struct Streams {
    all: Vec<Stream>,
    next: u32,
}

pub type Mixture = [[i32; 2]; FRAMES_PER_PAGE];

impl Stream {
    fn waiting(&self) -> usize {
        match &self.source {
            Source::Queue(frames) => frames.len(),
            Source::Pcm(pcm) => pcm.ready_to_play(),
        }
    }

    fn is_playing(&self) -> bool {
        match &self.source {
            Source::Queue(frames) => !frames.is_empty(),
            Source::Pcm(pcm) => pcm.is_playing(),
        }
    }

    fn mix_into(&mut self, mixture: &mut [[i32; 2]], chance: Chance) -> usize {
        let wanted = mixture.len();
        let mut add = |at: usize, frame: Frame| {
            mixture[at].iter_mut().zip(frame).for_each(|(sum, sample)| *sum += i32::from(sample));
        };
        match &mut self.source {
            Source::Queue(frames) => {
                let count = frames.len().min(wanted);
                frames.drain(..count).enumerate().for_each(|(at, frame)| add(at, frame));
                count
            }
            Source::Pcm(pcm) => pcm.play(wanted, chance, add),
        }
    }
}

impl Streams {
    pub const fn new() -> Self {
        Self { all: Vec::new(), next: MUSIC.0 + 1 }
    }

    fn find(&mut self, id: Id) -> Option<&mut Stream> {
        self.all.iter_mut().find(|stream| stream.id == id)
    }

    fn insert(&mut self, id: Id, source: Source) -> Option<()> {
        (self.all.len() < MOST_STREAMS && self.all.try_reserve(1).is_ok()).then_some(())?;
        self.all.push(Stream { id, source, is_leaving: false, end: 0 });
        Some(())
    }

    pub fn add(&mut self, source: Source) -> Option<Id> {
        let id = Id(self.next);
        self.insert(id, source)?;
        self.next = self.next.checked_add(1).unwrap_or(MUSIC.0 + 1);
        Some(id)
    }

    pub fn leave(&mut self, id: Id) {
        if let Some(stream) = self.find(id) {
            stream.is_leaving = true;
        }
        self.remove_silent();
    }

    fn remove_silent(&mut self) {
        self.all.retain(|stream| !stream.is_leaving || stream.waiting() > 0);
    }

    pub fn pcm(&mut self, id: Id) -> Option<&mut Pcm> {
        match &mut self.find(id)?.source {
            Source::Pcm(pcm) => Some(pcm),
            Source::Queue(_) => None,
        }
    }

    pub fn recording(&mut self) -> Option<&mut Pcm> {
        self.all.iter_mut().find_map(|stream| match &mut stream.source {
            Source::Pcm(pcm) if pcm.records() && pcm.is_running() => Some(pcm),
            _ => None,
        })
    }

    fn queue(&mut self, id: Id) -> Option<&mut VecDeque<Frame>> {
        if self.find(id).is_none() && [OWN, MUSIC].contains(&id) {
            self.insert(id, Source::Queue(VecDeque::new()))?;
        }
        match &mut self.find(id)?.source {
            Source::Queue(frames) => Some(frames),
            Source::Pcm(_) => None,
        }
    }

    pub fn write(&mut self, id: Id, frames: &[Frame]) -> usize {
        let Some(queue) = self.queue(id) else { return 0 };
        if queue.capacity() == 0 && queue.try_reserve_exact(MOST_WAITING).is_err() {
            return 0;
        }
        let count = frames.len().min(MOST_WAITING - queue.len());
        queue.extend(&frames[..count]);
        count
    }

    pub fn waiting(&mut self, id: Id) -> usize {
        self.find(id).map_or(0, |stream| stream.waiting())
    }

    pub fn clear(&mut self, id: Id) {
        if let Some(Stream { source: Source::Queue(frames), .. }) = self.find(id) {
            frames.clear();
        }
    }

    pub fn end_of(&mut self, id: Id) -> u64 {
        self.find(id).map_or(0, |stream| stream.end)
    }

    pub fn are_playing(&self) -> bool {
        self.all.iter().any(Stream::is_playing)
    }

    /// As much as every stream has, so that none of them gets a gap before it is late.
    pub fn ready_in_all(&self) -> usize {
        self.all.iter().filter(|stream| stream.is_playing()).map(Stream::waiting).min().unwrap_or(0)
    }

    /// `card` is where the card is, if this is the last chance to play something before it gets here.
    pub fn mix(&mut self, mixture: &mut [[i32; 2]], start: u64, card: Option<u64>) -> bool {
        let mut has_sound = false;
        for stream in &mut self.all {
            let chance = match card {
                None => Chance::More,
                Some(card) if card < stream.end => Chance::Last,
                Some(_) => Chance::Gone,
            };
            let count = stream.mix_into(mixture, chance);
            if count > 0 {
                stream.end = start + count as u64;
                has_sound = true;
            }
        }
        self.remove_silent();
        has_sound
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_streams_are_heard_together() {
        let mut streams = Streams::new();
        let [first, second] = [0, 1].map(|_| streams.add(Source::Queue(VecDeque::new())).unwrap());
        assert_eq!(streams.write(first, &[[1000, -1000]; 3]), 3);
        assert_eq!(streams.write(second, &[[30_000, 5]; 2]), 2);
        assert_eq!((streams.are_playing(), streams.ready_in_all()), (true, 2));
        let mut mixture = [[0; 2]; 4];
        streams.leave(first);
        assert!(streams.mix(&mut mixture, 700, Some(600)));
        assert_eq!(mixture, [[31_000, -995], [31_000, -995], [1000, -1000], [0, 0]]);
        assert_eq!((streams.end_of(second), streams.waiting(second), streams.are_playing()), (702, 0, false));
        assert_eq!((streams.write(first, &[[1, 1]]), streams.write(OWN, &[[1, 1]])), (0, 1));
    }
}
