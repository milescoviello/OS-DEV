#![no_std]
#![no_main]

use programs::board::Place;
use ulib::Color::*;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, wait_for_key};
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, uptime_ms};

const SIZE: usize = 4;
const LAST: Place = Place { row: SIZE - 1, column: SIZE - 1 };
const SHUFFLES: u32 = 400;

struct Game {
    tiles: [[usize; SIZE]; SIZE],
    gap: Place,
    moves: u32,
    is_solved: bool,
}

/// The gap counts as the last tile, and is not shown.
const GAP: usize = SIZE * SIZE;

impl Game {
    fn new(random: &mut Random) -> Self {
        let tiles = core::array::from_fn(|row| core::array::from_fn(|column| row * SIZE + column + 1));
        let mut game = Self { tiles, gap: LAST, moves: 0, is_solved: false };
        for _ in 0..SHUFFLES {
            game.move_gap([[-1, 0], [1, 0], [0, -1], [0, 1]][random.below(4) as usize]);
        }
        game.is_solved = game.is_in_order();
        game
    }

    fn is_in_order(&self) -> bool {
        self.tiles.as_flattened().is_sorted()
    }

    fn move_gap(&mut self, step: [isize; 2]) -> bool {
        let Some(next) = self.gap.away(step, [SIZE; 2]) else { return false };
        self.tiles[self.gap.row][self.gap.column] = self.tiles[next.row][next.column];
        self.tiles[next.row][next.column] = GAP;
        self.gap = next;
        true
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "\n  15-Puzzle");
        print!(in Green, "    moves={}  best=", self.moves);
        match best.best {
            0 => print!("-\n\n"),
            moves => print!("{moves}\n\n"),
        }
        for row in self.tiles {
            print!("     ");
            for tile in row {
                ulib::set_color(if tile % 2 == 1 { Violet } else { Sky });
                if tile == GAP { print!("    ") } else { print!(" {tile:2} ") }
            }
            print!(in Green, "\n\n");
        }
        if self.is_solved {
            print!(in Teal, "  Solved in {} moves!  (n = new)", self.moves);
        } else {
            print!("  arrows slide a tile into the gap");
        }
        print!(in Green, "\n  n new   q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("FIFTEEN.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    loop {
        let step = match wait_for_key() {
            b'q' | b'Q' => return,
            b'n' | b'N' => {
                game = Game::new(&mut random);
                game.show(&best);
                continue;
            }
            UP => [1, 0],
            DOWN => [-1, 0],
            LEFT => [0, 1],
            RIGHT => [0, -1],
            _ => continue,
        };
        if game.is_solved || !game.move_gap(step) {
            continue;
        }
        game.moves += 1;
        if game.is_in_order() {
            game.is_solved = true;
            best.lower_to(game.moves);
            beep(880, 120);
            beep(1320, 140);
        }
        game.show(&best);
    }
}

ulib::main!(run);
