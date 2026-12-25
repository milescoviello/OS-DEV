use core::mem::take;

use crate::system::System;

const FRAMES: u64 = 300;
const MILLION: u64 = 1_000_000;

#[derive(Default)]
struct Frames {
    start_ms: Option<u64>,
    count: u64,
    drawing: u64,
    showing: u64,
}

#[derive(Default)]
pub struct Statistics {
    whole: Frames,
    part: Frames,
}

impl Frames {
    fn add(&mut self, [drawing, showing]: [u64; 2], ms: u64) -> Option<(u64, Self)> {
        let start = *self.start_ms.get_or_insert(ms);
        self.count += 1;
        self.drawing += drawing;
        self.showing += showing;
        (self.count == FRAMES).then(|| {
            let full = take(self);
            self.start_ms = Some(ms);
            (ms - start, full)
        })
    }
}

fn per_second(ms: u64) -> u64 {
    (FRAMES * 1000).checked_div(ms).unwrap_or(0)
}

impl Statistics {
    pub fn add_whole(&mut self, cycles: [u64; 2], system: &impl System) {
        let Some((ms, Frames { drawing, showing, .. })) = self.whole.add(cycles, system.ms()) else { return };
        system.log(format_args!(
            "[frame] {FRAMES} frames in {ms} ms = {} fps: render {} Mcyc, present {} Mcyc ({}% of the frame is the \
             scene draw)",
            per_second(ms),
            drawing / MILLION,
            showing / MILLION,
            drawing * 100 / (drawing + showing + 1)
        ));
    }

    pub fn add_part(&mut self, cycles: [u64; 2], system: &impl System) {
        let Some((ms, Frames { drawing, showing, .. })) = self.part.add(cycles, system.ms()) else { return };
        system.log(format_args!(
            "[frame] PARTIAL (client content only): {FRAMES} in {ms} ms = {} fps, draw {} Mcyc, present {} Mcyc",
            per_second(ms),
            drawing / MILLION,
            showing / MILLION
        ));
    }
}
