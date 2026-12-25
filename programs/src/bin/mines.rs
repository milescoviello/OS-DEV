#![no_std]
#![no_main]

use programs::board::{Place, at, framed};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::score::Score;
use ulib::time::seconds_today;
use ulib::{Random, clear, print};

const SIZE: usize = 9;
const MINES: usize = 10;
const SEED: u32 = 0x2545_F491;
const DIGIT_COLORS: [Color; 8] = [Blue, Lime, Red, Violet, Coral, Teal, Gold, Grey];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Hidden,
    Open,
    Flagged,
}

#[derive(Clone, Copy, Default)]
struct Cell {
    has_mine: bool,
    state: State,
}

struct Game {
    cells: [[Cell; SIZE]; SIZE],
    cursor: Place,
    started: Option<i32>,
    is_dead: bool,
    has_won: bool,
}

fn around(place: Place) -> impl Iterator<Item = Place> {
    let steps = (-1..=1).flat_map(|down| (-1..=1).map(move |across| [down, across]));
    steps.filter_map(move |step| place.away(step, [SIZE; 2]))
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let cells = [[Cell::default(); SIZE]; SIZE];
        let cursor = at(SIZE / 2, SIZE / 2);
        let mut game = Self { cells, cursor, started: None, is_dead: false, has_won: false };
        let mut left = MINES;
        while left > 0 {
            let column = random.below(SIZE as u32) as usize;
            let cell = game.cell(at(random.below(SIZE as u32) as usize, column));
            left -= usize::from(!cell.has_mine);
            cell.has_mine = true;
        }
        game
    }

    fn cell(&mut self, place: Place) -> &mut Cell {
        &mut self.cells[place.row][place.column]
    }

    fn mines_around(&self, place: Place) -> usize {
        around(place).filter(|place| self.cells[place.row][place.column].has_mine).count()
    }

    fn open(&mut self, place: Place) {
        let cell = self.cell(place);
        if cell.state != State::Hidden {
            return;
        }
        cell.state = State::Open;
        if cell.has_mine {
            self.is_dead = true;
        } else if self.mines_around(place) == 0 {
            around(place).for_each(|place| self.open(place));
        }
    }

    fn try_place(&mut self, best: &mut Score) {
        if self.cell(self.cursor).state == State::Flagged {
            return;
        }
        let started = *self.started.get_or_insert_with(seconds_today);
        self.open(self.cursor);
        let is_done = |cell: &Cell| cell.has_mine || cell.state == State::Open;
        self.has_won = !self.is_dead && self.cells.as_flattened().iter().all(is_done);
        if self.has_won {
            best.lower_to((seconds_today() - started).rem_euclid(86_400).max(1) as u32);
        }
    }

    fn flag(&mut self) {
        let cell = self.cell(self.cursor);
        cell.state = match cell.state {
            State::Hidden => State::Flagged,
            State::Flagged => State::Hidden,
            State::Open => State::Open,
        };
    }

    fn name(&self, place: Place) -> (u8, Color) {
        let Cell { has_mine, state } = self.cells[place.row][place.column];
        match state {
            State::Flagged => (b'F', Red),
            State::Hidden if !(self.is_dead && has_mine) => (b'#', Grey),
            _ if has_mine => (b'*', Coral),
            _ => match self.mines_around(place) {
                0 => (b'.', Grey),
                count => (b'0' + count as u8, DIGIT_COLORS[count - 1]),
            },
        }
    }

    fn show(&self, best: &Score) {
        let flags = self.cells.as_flattened().iter().filter(|cell| cell.state == State::Flagged).count();
        clear();
        print!(in Grey, "  Mines  left: {:02}  best: ", MINES.saturating_sub(flags));
        match best.best {
            0 => print!("--\n\n"),
            seconds => print!("{seconds}s\n\n"),
        }
        for row in 0..SIZE {
            print_cells((0..SIZE).map(|column| at(row, column)).flat_map(|place| {
                let (name, color) = self.name(place);
                let is_cursor = place == self.cursor;
                framed(name, if is_cursor { Yellow } else { color }, is_cursor)
            }));
            print!("\n");
        }
        print!(in Green, "\n  arrows move, space reveal, f flag, r restart, q quit");
        if self.is_dead {
            print!("\n  *** BOOM - you hit a mine! (r to retry) ***");
        } else if self.has_won {
            print!("\n  *** cleared! you win! (r to play again) ***");
        }
    }
}

fn run() {
    let mut random = Random::from_time(SEED);
    let mut best = Score::load("MINES.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    loop {
        match wait_for_key() {
            b'q' => return,
            b'r' => game = Game::new(&mut random),
            _ if game.is_dead || game.has_won => continue,
            b' ' | ENTER => game.try_place(&mut best),
            b'f' => game.flag(),
            key => {
                if !game.cursor.move_by_key(key, [SIZE; 2]) {
                    continue;
                }
            }
        }
        game.show(&best);
    }
}

ulib::main!(run);
