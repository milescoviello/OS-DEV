use super::{Frame, PAGE, PAGES, hda};
use crate::shared::Buffer;

const BYTES: usize = PAGE * PAGES;
const FRAME_BYTES: usize = size_of::<Frame>();
/// The card may be writing the page that comes next.
const MOST_WAITING_BYTES: usize = BYTES - PAGE;

pub struct Recorder {
    pages: Buffer,
    is_running: bool,
    written: usize,
    waiting: usize,
}

impl Recorder {
    pub const fn new(pages: Buffer) -> Self {
        Self { pages, is_running: false, written: 0, waiting: 0 }
    }

    pub const fn waiting(&self) -> usize {
        self.waiting / FRAME_BYTES
    }

    /// The oldest sound is lost when nobody takes it.
    fn go_to(&mut self, written: usize) {
        self.waiting = (self.waiting + (written + BYTES - self.written) % BYTES).min(MOST_WAITING_BYTES);
        self.written = written;
    }

    pub fn follow(&mut self, device: &hda::Device) {
        if self.is_running {
            self.go_to(device.bytes_recorded() % BYTES / FRAME_BYTES * FRAME_BYTES);
        }
    }

    pub fn take(&mut self, device: &hda::Device, out: &mut [Frame]) -> Option<usize> {
        if !self.is_running {
            device.start_recording()?;
            (self.is_running, self.written, self.waiting) = (true, 0, 0);
        }
        self.follow(device);
        let count = out.len().min(self.waiting());
        for frame in &mut out[..count] {
            let at = (self.written + BYTES - self.waiting) % BYTES;
            let [left, right]: [u16; 2] = [self.pages.read(at), self.pages.read(at + 2)];
            *frame = [left.cast_signed(), right.cast_signed()];
            self.waiting -= FRAME_BYTES;
        }
        Some(count)
    }

    pub fn stop(&mut self, device: &hda::Device) {
        if self.is_running {
            device.stop_recording();
            self.is_running = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_follows_the_card_around_and_keeps_the_newest() {
        let mut recorder = Recorder::new(Buffer::new(BYTES).unwrap());
        recorder.go_to(BYTES - 8);
        assert_eq!(recorder.waiting(), MOST_WAITING_BYTES / FRAME_BYTES);
        recorder.waiting = 0;
        recorder.go_to(16);
        assert_eq!((recorder.waiting(), recorder.written), (6, 16));
    }
}
