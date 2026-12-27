use alloc::boxed::Box;
use alloc::vec::Vec;

use super::recorder::Recorder;
use super::streams::{Id, MUSIC, Mixture, Streams};
use super::volume::Gain;
use super::{Device, FRAMES_AT_ONCE, FRAMES_PER_PAGE, FRAMES_PER_SECOND, Frame, PAGES};
use crate::shared::Buffer;
use crate::timer::HZ;

const RING: u64 = (PAGES * FRAMES_PER_PAGE) as u64;
const FRAMES_PER_TICK: u64 = FRAMES_PER_SECOND as u64 / HZ;
/// The emulated cards read this much at once. A real one goes on evenly, which the player finds out.
const LARGEST_JUMP: u64 = 2048;
/// A card reads up to 50 ms before it plays, and what it has not played is lost when it stops.
const TO_THE_SPEAKER: u64 = 3072;
const TICKS_BETWEEN_LOOKS_AT_JACKS: u32 = 50;

pub struct Music {
    pub frames: Vec<Frame>,
    pub played: usize,
}

/// All places are counted from the first frame that the card ever played.
pub struct Player {
    pub device: Device,
    pub streams: Streams,
    pub recorder: Recorder,
    pub music: Option<Music>,
    pages: Buffer,
    mixture: Box<Mixture>,
    is_running: bool,
    read: u64,
    next: u64,
    end_of_sound: u64,
    jump: u64,
    ticks: u32,
}

/// The card went back a little if this is more than half of the ring: its two counters are read one after the other.
const fn moved(before: u64, now: u64) -> u64 {
    let moved = (now + RING - before % RING) % RING;
    if moved > RING / 2 { 0 } else { moved }
}

impl Player {
    pub fn new(device: Device, pages: Buffer, recorded: Buffer) -> Self {
        Self {
            device,
            streams: Streams::new(),
            recorder: Recorder::new(recorded),
            music: None,
            pages,
            mixture: Box::new([[0; 2]; FRAMES_PER_PAGE]),
            is_running: false,
            read: 0,
            next: 0,
            end_of_sound: 0,
            jump: LARGEST_JUMP,
            ticks: 0,
        }
    }

    fn put(&self, at: u64, frame: Frame) {
        let [left, right] = frame.map(|sample| u32::from(sample.cast_unsigned()));
        self.pages.write((at % RING) as usize * size_of::<Frame>(), left | right << 16);
    }

    fn mix(&mut self, count: usize, is_last_chance: bool) {
        let mixture = &mut self.mixture[..count];
        mixture.fill([0; 2]);
        let has_sound = self.streams.mix(mixture, self.next, is_last_chance.then_some(self.read));
        let gain = Gain::now();
        for (at, &sums) in self.mixture[..count].iter().enumerate() {
            self.put(self.next + at as u64, gain.apply(sums));
        }
        self.next += count as u64;
        if has_sound {
            self.end_of_sound = self.next;
        }
    }

    /// The time from here to the speaker is lost for whoever plays a game, so as little as possible is ahead.
    fn least_ahead(&self) -> u64 {
        self.jump + FRAMES_PER_TICK
    }

    fn fill(&mut self) {
        self.next = self.next.max(self.read);
        let least = self.read + self.least_ahead();
        let most = least + FRAMES_PER_TICK;
        while self.next < most {
            let count = self.streams.ready_in_all().min((most - self.next) as usize).min(FRAMES_PER_PAGE);
            if count == 0 {
                break;
            }
            self.mix(count, false);
        }
        while self.next < least {
            self.mix(((least - self.next) as usize).min(FRAMES_PER_PAGE), true);
        }
    }

    fn start(&mut self) {
        self.read = self.read.next_multiple_of(RING);
        self.jump = LARGEST_JUMP;
        (0..RING).for_each(|at| self.put(at, Frame::default()));
        self.next = self.read + self.least_ahead();
        self.fill();
        self.device.start();
        self.is_running = true;
    }

    pub fn stop(&mut self) {
        self.device.stop();
        self.is_running = false;
    }

    fn is_silent(&self) -> bool {
        !self.streams.are_playing() && self.read >= self.end_of_sound + TO_THE_SPEAKER
    }

    pub fn is_over(&mut self, id: Id) -> bool {
        let end = self.streams.end_of(id);
        self.streams.waiting(id) == 0 && (!self.is_running || self.read >= end + TO_THE_SPEAKER)
    }

    pub fn frames_on_the_way(&self) -> u64 {
        if self.is_running { self.next.saturating_sub(self.read) } else { 0 }
    }

    pub fn feed_music(&mut self) {
        let Some(mut music) = self.music.take() else { return };
        music.played += self.streams.write(MUSIC, &music.frames[music.played..]);
        self.music = Some(music);
    }

    fn record(&mut self) {
        let Device::Hda(device) = &mut self.device else { return };
        self.recorder.follow(device);
        let mut frames = [Frame::default(); FRAMES_AT_ONCE];
        if let Some(pcm) = self.streams.recording() {
            while let Some(count @ 1..) = self.recorder.take(device, &mut frames) {
                pcm.record(&frames[..count]);
            }
        }
    }

    fn follow_card(&mut self) {
        let moved = moved(self.read, self.device.frame_playing() as u64);
        (0..moved).for_each(|at| self.put(self.read + at, Frame::default()));
        self.read += moved;
        self.jump = moved.max(self.jump - self.jump / 64);
    }

    pub fn work(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
        self.record();
        if let Device::Hda(device) = &mut self.device
            && self.ticks.is_multiple_of(TICKS_BETWEEN_LOOKS_AT_JACKS)
        {
            device.look_at_jacks();
        }
        self.feed_music();
        if !self.is_running {
            if self.streams.are_playing() {
                self.start();
            }
            return;
        }
        self.follow_card();
        self.fill();
        if self.is_silent() {
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_of_the_card_goes_around_the_ring() {
        assert_eq!(moved(RING * 3 + 10, 500), 490);
        assert_eq!(moved(RING * 3 - 10, 5), 15);
        assert_eq!((moved(100, 90), moved(100, 100)), (0, 0));
    }
}
