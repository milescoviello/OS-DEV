#![no_std]
#![no_main]

use programs::board::{Place, at};
use ulib::Color::*;
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{Random, clear, print, sleep_ms, uptime_ms};

const SIZE: usize = 4;
const CARDS: usize = SIZE * SIZE;
const PAIRS: usize = CARDS / 2;

struct Game {
    cards: [u8; CARDS],
    is_found: [bool; CARDS],
    cursor: Place,
    open: [Option<usize>; 2],
    tries: u32,
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut cards = core::array::from_fn(|index| b'A' + index as u8 / 2);
        for last in (1..CARDS).rev() {
            cards.swap(last, random.below(last as u32 + 1) as usize);
        }
        Self { cards, is_found: [false; CARDS], cursor: at(0, 0), open: [None; 2], tries: 0 }
    }

    fn pairs(&self) -> usize {
        self.is_found.iter().filter(|is_found| **is_found).count() / 2
    }

    fn turn(&mut self) {
        let card = self.cursor.row * SIZE + self.cursor.column;
        if self.is_found[card] || self.open[0] == Some(card) {
            return;
        }
        let Some(first) = self.open[0] else {
            self.open[0] = Some(card);
            return self.show();
        };
        self.open[1] = Some(card);
        self.show();
        self.tries += 1;
        if self.cards[first] == self.cards[card] {
            (self.is_found[first], self.is_found[card]) = (true, true);
            beep(880, 80);
            if self.pairs() == PAIRS {
                beep(1320, 200);
            }
        } else {
            sleep_ms(750);
        }
        self.open = [None; 2];
        self.show();
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Memory");
        print!(in Green, "       pairs ");
        print!(in Red, "{}", self.pairs());
        print!(in Green, "/8   tries {}\n\n", self.tries);
        for row in 0..SIZE {
            print!("      ");
            print_cells((0..SIZE).flat_map(|column| {
                let card = row * SIZE + column;
                let (name, color) = match (self.is_found[card], self.open.contains(&Some(card))) {
                    (true, _) => (self.cards[card], Teal),
                    (false, true) => (self.cards[card], Sky),
                    (false, false) => (b'?', Grey),
                };
                let [left, right] = if self.cursor == at(row, column) { *b"[]" } else { *b"  " };
                [left, name, name, right].map(|character| (character, color))
            }));
            print!(in Green, "\n\n");
        }
        if self.pairs() == PAIRS {
            print!(in Teal, "  Cleared in {} tries!  (n = new)", self.tries);
        } else {
            print!("  arrows move  space flip");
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
            b'n' | b'N' => {
                game = Game::new(&mut random);
                game.show();
            }
            _ if game.pairs() == PAIRS => {}
            b' ' | ENTER | b'\r' => game.turn(),
            key => {
                if game.cursor.move_by_key(key, [SIZE; 2]) {
                    game.show();
                }
            }
        }
    }
}

ulib::main!(run);
