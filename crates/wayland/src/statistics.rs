use crate::host::Host;
use crate::wire::Id;

const MOST_SURFACES: usize = 8;

#[derive(Clone, Copy)]
struct Frames {
    surface: Id,
    size: [u32; 2],
    count: u64,
}

pub struct FrameRate {
    start_ms: u64,
    surfaces: [Frames; MOST_SURFACES],
    len: usize,
}

impl FrameRate {
    pub const fn new() -> Self {
        Self { start_ms: 0, surfaces: [Frames { surface: 0, size: [0, 0], count: 0 }; MOST_SURFACES], len: 0 }
    }

    pub fn note(&mut self, surface: Id, size: [u32; 2], host: &impl Host) {
        const EVERY_MS: u64 = 1000;
        let now = host.ms();
        if self.start_ms == 0 {
            return self.start_ms = now;
        }
        self.add(surface, size);
        let ms = now - self.start_ms;
        if ms < EVERY_MS {
            return;
        }
        let known = &mut self.surfaces[..self.len];
        let total: u64 = known.iter().map(|frames| frames.count).sum();
        if let Some(Frames { surface, size: [width, height], count }) = known.iter().max_by_key(|frames| frames.count) {
            host.log(format_args!(
                "[fps] {ms} ms: surface {surface} {width}x{height} committed {count} frame(s) = {} fps (busiest of {}, \
                 {total} commit(s) in total)",
                count * 1000 / ms,
                known.len()
            ));
        }
        known.iter_mut().for_each(|frames| frames.count = 0);
        self.start_ms = now;
    }

    fn add(&mut self, surface: Id, size: [u32; 2]) {
        let known = self.surfaces[..self.len].iter().position(|frames| frames.surface == surface);
        let index = known.unwrap_or(self.len);
        let Some(frames) = self.surfaces.get_mut(index) else { return };
        if known.is_none() {
            self.len += 1;
            *frames = Frames { surface, size, count: 0 };
        }
        frames.size = size;
        frames.count += 1;
    }
}

pub struct Latency {
    start: Option<u64>,
    first_answer: Option<u64>,
    samples: u64,
    whole: Cycles,
    until_answer: Cycles,
}

#[derive(Clone, Copy)]
struct Cycles {
    sum: u64,
    least: u64,
    most: u64,
}

impl Cycles {
    const NONE: Self = Self { sum: 0, least: u64::MAX, most: 0 };

    fn add(&mut self, cycles: u64) {
        self.sum += cycles;
        self.least = self.least.min(cycles);
        self.most = self.most.max(cycles);
    }
}

impl Latency {
    pub const fn new() -> Self {
        Self { start: None, first_answer: None, samples: 0, whole: Cycles::NONE, until_answer: Cycles::NONE }
    }

    pub fn is_waiting(&self) -> bool {
        self.start.is_some()
    }

    pub fn start(&mut self, host: &impl Host) {
        self.start.get_or_insert_with(|| host.cycles());
    }

    pub fn note_answer(&mut self, host: &impl Host) {
        self.first_answer.get_or_insert_with(|| host.cycles());
    }

    pub fn stop(&mut self, host: &impl Host) {
        const THOUSAND: u64 = 1000;
        const ALL_REPORTED: u64 = 4;
        const REPORTED_EVERY: u64 = 10;
        let Some(start) = self.start.take() else { return };
        if let Some(answer) = self.first_answer.take() {
            self.until_answer.add(answer - start);
        }
        let last = host.cycles() - start;
        self.whole.add(last);
        self.samples += 1;
        if self.samples > ALL_REPORTED && !self.samples.is_multiple_of(REPORTED_EVERY) {
            return;
        }
        host.log(format_args!(
            "[inputlat] input -> commit: {} samples, last {} Kcyc, min {}, mean {}, max {} Kcyc | OURS (input -> the \
             client's first request): mean {}, max {} Kcyc",
            self.samples,
            last / THOUSAND,
            self.whole.least / THOUSAND,
            self.whole.sum / self.samples / THOUSAND,
            self.whole.most / THOUSAND,
            self.until_answer.sum / self.samples / THOUSAND,
            self.until_answer.most / THOUSAND
        ));
    }
}
