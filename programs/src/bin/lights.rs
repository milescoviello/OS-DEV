#![no_std]
#![no_main]

use programs::board::{Place, at};
use ulib::Color::*;
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{Random, clear, print, uptime_ms};

const SIZE: usize = 5;

struct Game {
    lights: [[bool; SIZE]; SIZE],
    cursor: Place,
    moves: u32,
}

fn random_place(random: &mut Random) -> Place {
    let column = random.below(SIZE as u32) as usize;
    at(random.below(SIZE as u32) as usize, column)
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut game = Self { lights: [[false; SIZE]; SIZE], cursor: at(0, 0), moves: 0 };
        for _ in 0..4 + random.below(6) {
            game.press(random_place(random));
        }
        if game.count() == 0 {
            game.press(random_place(random));
        }
        game
    }

    fn press(&mut self, place: Place) {
        for step in [[0, 0], [-1, 0], [1, 0], [0, -1], [0, 1]] {
            if let Some(place) = place.away(step, [SIZE; 2]) {
                self.lights[place.row][place.column] ^= true;
            }
        }
    }

    fn count(&self) -> usize {
        self.lights.as_flattened().iter().filter(|is_lit| **is_lit).count()
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Lights Out");
        print!(in Green, "     lit={}  moves={}\n\n", self.count(), self.moves);
        for row in 0..SIZE {
            print!("    ");
            print_cells((0..SIZE).flat_map(|column| {
                let (name, color) = if self.lights[row][column] { (b'#', Sky) } else { (b'.', Grey) };
                let [left, right] = if self.cursor == at(row, column) { *b"[]" } else { *b"  " };
                [left, name, name, right].map(|character| (character, color))
            }));
            print!("\n");
        }
        if self.count() == 0 {
            print!(in Teal, "\n  Solved in {} moves!  (n = new)", self.moves);
        } else {
            print!(in Green, "\n  arrows move  space toggle");
        }
        print!(in Green, "\n  n new board   q quit\n");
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
            _ if game.count() == 0 => continue,
            b' ' | ENTER | b'\r' => {
                game.press(game.cursor);
                game.moves += 1;
                if game.count() == 0 {
                    beep(880, 120);
                    beep(1320, 120);
                }
            }
            key => {
                if !game.cursor.move_by_key(key, [SIZE; 2]) {
                    continue;
                }
            }
        }
        game.show();
    }
}

ulib::main!(run);
