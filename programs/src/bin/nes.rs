#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use nes::{Button, HEIGHT, Machine, WIDTH};
use programs::cartridges::{Console, button, play};
use ulib::sound::{SAMPLES_PER_SECOND, add_to_stream};

const BUTTONS: [(u8, Button); 8] = [
    (button::UP, Button::Up),
    (button::DOWN, Button::Down),
    (button::LEFT, Button::Left),
    (button::RIGHT, Button::Right),
    (button::A, Button::A),
    (button::B, Button::B),
    (button::START, Button::Start),
    (button::SELECT, Button::Select),
];

struct Nes {
    machine: Machine,
    samples: Vec<i16>,
    frames: Vec<[i16; 2]>,
}

impl Console for Nes {
    const NAME: &str = "NES";
    const PROGRAM: &str = "nes";
    const ENDING: &[u8] = b".NES";
    const SIZE: [usize; 2] = [WIDTH, HEIGHT];
    const FRAME_US: u64 = 16_639;

    fn open(file: &[u8]) -> Option<Self> {
        let machine = Machine::new(file, SAMPLES_PER_SECOND).ok()?;
        Some(Self { machine, samples: Vec::new(), frames: Vec::new() })
    }

    fn run_frame(&mut self, buttons: u8) {
        for (bit, button) in BUTTONS {
            self.machine.hold(0, button, buttons & bit != 0);
        }
        self.machine.run_frame();
        self.machine.take_samples(&mut self.samples);
        self.frames.clear();
        self.frames.extend(self.samples.drain(..).map(|sample| [sample; 2]));
        add_to_stream(&self.frames);
    }

    fn pixels(&self) -> &[u32] {
        self.machine.pixels()
    }
}

ulib::main!(play::<Nes>);
