#![no_std]
#![no_main]

use programs::board::{Place, at};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{BACK, DELETE, ESCAPE, wait_for_key};
use ulib::sound::beep;
use ulib::{clear, print};

const SIZE: usize = 9;
const PUZZLES: [&[u8; SIZE * SIZE]; 3] = [
    b"53..7....6..195....98....6.8...6...34..8.3..17...2...6.6....28....419..5....8..79",
    b"8..........36......7..9.2...5...7.......457.....1...3...1....68..85...1..9....4..",
    b"5.4.7.9.2.7.1.5.4.1.8.4.5.7.5.7.1.2.4.6.5.7.1.1.9.4.5.9.1.3.2.4.8.4.9.3.3.5.8.1.9",
];
const RULE: &str = "+---------+---------+---------+\n";
const FREE: u8 = b'.';

struct Game {
    puzzle: usize,
    cells: [u8; SIZE * SIZE],
    cursor: Place,
}

fn index(place: Place) -> usize {
    place.row * SIZE + place.column
}

impl Game {
    fn new(puzzle: usize) -> Self {
        Self { puzzle, cells: *PUZZLES[puzzle], cursor: at(0, 0) }
    }

    fn is_given(&self, place: Place) -> bool {
        PUZZLES[self.puzzle][index(place)] != FREE
    }

    fn has_conflict(&self, place: Place) -> bool {
        let digit = self.cells[index(place)];
        let block = |place: Place| (place.row / 3, place.column / 3);
        let excludes = |other: &Place| {
            *other != place && (other.row == place.row || other.column == place.column || block(*other) == block(place))
        };
        digit != FREE && Place::all(SIZE, SIZE).filter(excludes).any(|other| self.cells[index(other)] == digit)
    }

    fn conflicts(&self) -> usize {
        Place::all(SIZE, SIZE).filter(|&place| self.has_conflict(place)).count()
    }

    fn is_solved(&self) -> bool {
        !self.cells.contains(&FREE) && self.conflicts() == 0
    }

    fn set(&mut self, digit: u8) {
        if self.is_given(self.cursor) {
            beep(220, 60);
        } else {
            self.cells[index(self.cursor)] = digit;
        }
    }

    fn cell(&self, place: Place) -> [(u8, Color); 3] {
        let ([left, right], color) = if place == self.cursor {
            (*b"[]", Cyan)
        } else if self.has_conflict(place) {
            (*b"()", Red)
        } else {
            (*b"  ", if self.is_given(place) { White } else { Green })
        };
        [(left, color), (self.cells[index(place)], color), (right, color)]
    }

    fn show(&self) {
        clear();
        if self.is_solved() {
            print!(in Lime, "  Sudoku    ** SOLVED! **\n");
        } else {
            print!(in Grey, "  Sudoku    conflicts: {}\n", self.conflicts());
        }
        for row in 0..SIZE {
            if row % 3 == 0 {
                print!(in Grey, "{RULE}");
            }
            for block in 0..3 {
                print!(in Grey, "|");
                print_cells((0..3).flat_map(|column| self.cell(at(row, block * 3 + column))));
            }
            print!(in Grey, "|\n");
        }
        print!("{RULE}");
        print!(in Green, " arrows move  1-9 set  0 clr  n new  q quit\n");
    }
}

fn run() {
    let mut game = Game::new(0);
    game.show();
    let mut was_solved = false;
    loop {
        match wait_for_key() {
            b'q' | ESCAPE => return,
            b'n' => {
                game = Game::new((game.puzzle + 1) % PUZZLES.len());
                game.show();
                was_solved = false;
                continue;
            }
            digit @ b'1'..=b'9' => game.set(digit),
            b'0' | b' ' | BACK | DELETE => game.set(FREE),
            key => {
                if !game.cursor.move_by_key(key, [SIZE; 2]) {
                    continue;
                }
            }
        }
        game.show();
        let is_solved = game.is_solved();
        if is_solved && !was_solved {
            beep(660, 90);
            beep(880, 140);
        }
        was_solved = is_solved;
    }
}

ulib::main!(run);
