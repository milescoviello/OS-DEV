#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::{self, *};
use ulib::keys::{BACK, DELETE, ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{Random, clear, print, uptime_ms};

const PEGS: usize = 4;
const ROWS: usize = 10;
const COLORS: [Color; 6] = [Lime, Teal, Violet, Gold, Coral, Sky];

type Code = [usize; PEGS];

struct Game {
    secret: Code,
    guesses: Vec<Code>,
    typed: Vec<usize>,
}

fn compare(secret: Code, guess: Code) -> (usize, usize) {
    let right = secret.iter().zip(&guess).filter(|(a, b)| a == b).count();
    let count = |code: &Code, color: usize| code.iter().filter(|&&peg| peg == color).count();
    let shared = (0..COLORS.len()).map(|color| count(&secret, color).min(count(&guess, color))).sum::<usize>();
    (right, shared - right)
}

fn show_peg(color: usize, end: &str) {
    ulib::set_color(COLORS[color]);
    print!("{}{end}", color + 1);
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let secret = [0; PEGS].map(|_| random.below(COLORS.len() as u32) as usize);
        Self { secret, guesses: Vec::new(), typed: Vec::new() }
    }

    fn has_won(&self) -> bool {
        self.guesses.last() == Some(&self.secret)
    }

    fn is_over(&self) -> bool {
        self.has_won() || self.guesses.len() == ROWS
    }

    fn submit(&mut self) {
        let Ok(guess) = Code::try_from(self.typed.as_slice()) else { return };
        self.guesses.push(guess);
        self.typed.clear();
        if self.has_won() {
            beep(880, 120);
            beep(1320, 140);
        } else if self.is_over() {
            beep(196, 250);
        }
    }

    fn show_row(&self, row: usize) {
        if let Some(&guess) = self.guesses.get(row) {
            for color in guess {
                print!(" ");
                show_peg(color, "");
            }
            let (right, misplaced) = compare(self.secret, guess);
            print!("   ");
            print!(in Red, "{:#<right$}", "");
            print!(in Mint, "{:o<misplaced$}", "");
            print!(in Grey, "{:.<1$}", "", PEGS - right - misplaced);
        } else if row == self.guesses.len() && !self.is_over() {
            for peg in 0..PEGS {
                print!(" ");
                match self.typed.get(peg) {
                    Some(&color) => show_peg(color, ""),
                    None => print!(in Grey, "_"),
                }
            }
            print!(in Orange, "   <-");
        } else {
            print!(in Grey, " - - - -");
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Mastermind");
        print!(in Green, "   crack the 4-peg 1-6 code\n\n");
        for row in 0..ROWS {
            print!("   ");
            self.show_row(row);
            print!("\n");
        }
        print!("\n  ");
        if self.has_won() {
            print!(in Teal, "Cracked it in {}!  (n = new)", self.guesses.len());
        } else if self.is_over() {
            print!(in Red, "Out of guesses. Code: ");
            self.secret.into_iter().for_each(|color| show_peg(color, " "));
        } else {
            print!(in Green, "type 1-6  bksp erase  enter submit");
        }
        print!(in Green, "\n  n new   q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = Game::new(&mut random);
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'n' | b'N' => game = Game::new(&mut random),
            _ if game.is_over() => continue,
            key @ b'1'..=b'6' if game.typed.len() < PEGS => game.typed.push(usize::from(key - b'1')),
            BACK | DELETE => _ = game.typed.pop(),
            ENTER | b'\r' => game.submit(),
            _ => continue,
        }
        game.show();
    }
}

ulib::main!(run);
