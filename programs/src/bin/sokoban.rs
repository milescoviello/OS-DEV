#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::board::{Place, at};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, wait_for_key};
use ulib::sound::beep;
use ulib::{clear, print};

const LEVELS: [&[&[u8]]; 3] = [
    &[b"######", b"#@ $.#", b"######"],
    &[b"########", b"#      #", b"#@$  . #", b"# $  . #", b"#      #", b"########"],
    &[b"#######", b"#   . #", b"# $   #", b"#  @  #", b"#######"],
];

struct Game {
    level: usize,
    you: Place,
    boxes: Vec<Place>,
    pushes: u32,
    is_solved: bool,
}

impl Game {
    fn new(level: usize) -> Self {
        let find = |wanted: u8| {
            let rows = LEVELS[level].iter().enumerate();
            rows.flat_map(move |(row, cells)| {
                (0..cells.len()).filter(move |&column| cells[column] == wanted).map(move |column| at(row, column))
            })
        };
        let you = find(b'@').next().unwrap_or(at(1, 1));
        Self { level, you, boxes: find(b'$').collect(), pushes: 0, is_solved: false }
    }

    fn tile(&self, place: Place) -> u8 {
        LEVELS[self.level][place.row][place.column]
    }

    fn go(&mut self, direction: [isize; 2]) {
        let size = [LEVELS[self.level].len(), LEVELS[self.level][0].len()];
        let free = |from: Place| from.away(direction, size).filter(|&place| self.tile(place) != b'#');
        let Some(next) = free(self.you) else { return };
        if let Some(pushed) = self.boxes.iter().position(|&place| place == next) {
            let Some(to) = free(next).filter(|to| !self.boxes.contains(to)) else { return };
            self.boxes[pushed] = to;
            self.pushes += 1;
            if self.tile(to) == b'.' {
                beep(660, 25);
            }
        }
        self.you = next;
        if self.boxes.iter().all(|&place| self.tile(place) == b'.') {
            self.is_solved = true;
            beep(880, 120);
            beep(1320, 140);
        }
    }

    fn cell(&self, place: Place) -> (u8, Color) {
        match (self.tile(place), self.boxes.contains(&place)) {
            (b'#', _) => (b'#', Grey),
            (b'.', true) => (b'*', Teal),
            (_, true) => (b'$', Yellow),
            _ if self.you == place => (b'@', Violet),
            (b'.', false) => (b'.', Red),
            _ => (b' ', Green),
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Sokoban");
        print!(in Green, "    level {}/{}   pushes {}\n\n", self.level + 1, LEVELS.len(), self.pushes);
        for (row, cells) in LEVELS[self.level].iter().enumerate() {
            print!("    ");
            print_cells((0..cells.len()).map(|column| self.cell(at(row, column))));
            print!("\n");
        }
        if self.is_solved {
            print!(in Teal, "\n  Level solved!  (n = next level)");
        } else {
            print!(in Green, "\n  arrows push   r restart   n next");
        }
        print!(in Green, "\n  q quit\n");
    }
}

fn run() {
    let mut game = Game::new(0);
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => game = Game::new(game.level),
            b'n' | b'N' => game = Game::new((game.level + 1) % LEVELS.len()),
            _ if game.is_solved => continue,
            UP => game.go([-1, 0]),
            DOWN => game.go([1, 0]),
            LEFT => game.go([0, -1]),
            RIGHT => game.go([0, 1]),
            _ => continue,
        }
        game.show();
    }
}

ulib::main!(run);
