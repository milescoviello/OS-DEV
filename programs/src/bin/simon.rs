#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::{self, *};
use ulib::keys::wait_for_key;
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, set_color, sleep_ms};

struct Pad {
    name: &'static str,
    color: Color,
    hertz: u32,
}

const PADS: [Pad; 4] = [
    Pad { name: "RED", color: Red, hertz: 330 },
    Pad { name: "GRN", color: White, hertz: 392 },
    Pad { name: "CYN", color: Cyan, hertz: 494 },
    Pad { name: "YEL", color: Yellow, hertz: 587 },
];
const LONGEST: usize = 64;
const SEED: u32 = 0x2545_F491;
const YOUR_TURN: &str = "your turn! press 1-4";
const WATCH: &str = "watch...";

struct Game {
    sequence: Vec<usize>,
    repeated: usize,
    is_over: bool,
}

impl Game {
    fn new(random: &mut Random, best: &Score) -> Self {
        let mut game = Self { sequence: Vec::with_capacity(LONGEST), repeated: 0, is_over: false };
        game.grow(random, best);
        game
    }

    fn grow(&mut self, random: &mut Random, best: &Score) {
        self.sequence.push(random.below(PADS.len() as u32) as usize);
        self.repeated = 0;
        self.show(best, None, WATCH);
        sleep_ms(500);
        for &pad in &self.sequence {
            self.show(best, Some(pad), WATCH);
            beep(PADS[pad].hertz, 350);
            self.show(best, None, WATCH);
            sleep_ms(180);
        }
        self.show(best, None, YOUR_TURN);
    }

    fn press(&mut self, pad: usize, random: &mut Random, best: &mut Score) {
        self.show(best, Some(pad), YOUR_TURN);
        beep(PADS[pad].hertz, 180);
        if self.sequence[self.repeated] != pad {
            self.is_over = true;
            beep(150, 400);
            return self.show(best, None, "WRONG! game over.  SPACE = again");
        }
        self.repeated += 1;
        if self.repeated < self.sequence.len() {
            return self.show(best, None, YOUR_TURN);
        }
        best.raise_to(self.sequence.len() as u32);
        if self.sequence.len() < LONGEST {
            self.grow(random, best);
        } else {
            self.is_over = true;
            self.show(best, None, "MAX! you win!  SPACE = again");
        }
    }

    fn show(&self, best: &Score, lit: Option<usize>, message: &str) {
        clear();
        print!(in Cyan, "\n  Simon");
        print!(in Green, "     round {}     best ", self.sequence.len());
        print!(in Yellow, "{}\n\n", best.best);
        for (index, pad) in PADS.iter().enumerate() {
            set_color(if lit == Some(index) { pad.color } else { Grey });
            print!("   {}: [{}]\n", index + 1, pad.name);
        }
        print!(in Green, "\n  {message}\n  q quit\n");
    }
}

fn run() {
    let mut random = Random::from_time(SEED);
    let mut best = Score::load("SIMON.HI");
    let mut game = Game::new(&mut random, &best);
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b' ' if game.is_over => game = Game::new(&mut random, &best),
            key @ b'1'..=b'4' if !game.is_over => game.press((key - b'1').into(), &mut random, &mut best),
            _ => {}
        }
    }
}

ulib::main!(run);
