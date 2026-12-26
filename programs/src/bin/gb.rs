#![no_std]
#![no_main]

use gb::{Button, HEIGHT, Machine, WIDTH};
use programs::cartridges::{Console, button, play};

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

struct GameBoy(Machine);

impl Console for GameBoy {
    const NAME: &str = "Game Boy";
    const PROGRAM: &str = "gb";
    const ENDING: &[u8] = b".GB";
    const SIZE: [usize; 2] = [WIDTH, HEIGHT];
    const FRAME_US: u64 = 16_742;

    fn open(file: &[u8]) -> Option<Self> {
        Machine::new(file).ok().map(Self)
    }

    fn run_frame(&mut self, buttons: u8) {
        for (bit, button) in BUTTONS {
            self.0.hold(button, buttons & bit != 0);
        }
        self.0.run_frame();
    }

    fn pixels(&self) -> &[u32] {
        self.0.pixels()
    }
}

ulib::main!(play::<GameBoy>);
