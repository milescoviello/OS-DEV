#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::board::{Place, at};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{Random, clear, print, uptime_ms};

const SIZE: usize = 8;
const SHIPS: [usize; 5] = [5, 4, 3, 3, 2];
const ALL_HITS: usize = 17;

#[derive(Clone, Copy, Default)]
struct Cell {
    has_ship: bool,
    is_shot: bool,
}

struct Fleet([[Cell; SIZE]; SIZE]);

impl Fleet {
    fn new(random: &mut Random) -> Self {
        let mut fleet = Self([[Cell::default(); SIZE]; SIZE]);
        for len in SHIPS {
            let ship = loop {
                let step = if random.below(2) != 0 { [0, 1] } else { [1, 0] };
                let row = random.below(SIZE as u32) as usize;
                let first = at(row, random.below(SIZE as u32) as usize);
                let ship = (0..len as isize).map(|index| first.away(step.map(|part| part * index), [SIZE; 2]));
                let ship: Option<Vec<Place>> = ship.collect();
                if let Some(ship) = ship.filter(|ship| ship.iter().all(|&place| !fleet.cell(place).has_ship)) {
                    break ship;
                }
            };
            ship.into_iter().for_each(|place| fleet.cell(place).has_ship = true);
        }
        fleet
    }

    fn cell(&mut self, place: Place) -> &mut Cell {
        &mut self.0[place.row][place.column]
    }

    fn hits(&self) -> usize {
        self.0.as_flattened().iter().filter(|cell| cell.has_ship && cell.is_shot).count()
    }

    fn is_sunk(&self) -> bool {
        self.hits() == ALL_HITS
    }
}

struct Game {
    enemy: Fleet,
    yours: Fleet,
    cursor: Place,
    hunted: Vec<Place>,
    message: &'static str,
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let enemy = Fleet::new(random);
        let yours = Fleet::new(random);
        Self { enemy, yours, cursor: at(0, 0), hunted: Vec::new(), message: "Fire! (arrows + space)" }
    }

    fn is_over(&self) -> bool {
        self.enemy.is_sunk() || self.yours.is_sunk()
    }

    fn answer(&mut self, random: &mut Random) {
        let hunted = core::iter::from_fn(|| self.hunted.pop()).find(|&place| !self.yours.cell(place).is_shot);
        let place = hunted.unwrap_or_else(|| {
            loop {
                let row = random.below(SIZE as u32) as usize;
                let place = at(row, random.below(SIZE as u32) as usize);
                if !self.yours.cell(place).is_shot {
                    break place;
                }
            }
        });
        let cell = self.yours.cell(place);
        cell.is_shot = true;
        if cell.has_ship {
            beep(220, 60);
            let around = [[-1, 0], [1, 0], [0, -1], [0, 1]].into_iter().filter_map(|step| place.away(step, [SIZE; 2]));
            self.hunted.extend(around.filter(|place| !self.yours.0[place.row][place.column].is_shot));
        }
    }

    fn fire(&mut self, random: &mut Random) {
        let cell = self.enemy.cell(self.cursor);
        if cell.is_shot {
            return;
        }
        cell.is_shot = true;
        if cell.has_ship {
            self.message = "HIT!";
            beep(990, 60);
            if self.enemy.is_sunk() {
                beep(1320, 200);
                return;
            }
        } else {
            self.message = "miss - CPU's turn";
        }
        self.answer(random);
    }

    fn enemy_cell(&self, place: Place) -> (u8, Color) {
        let Cell { has_ship, is_shot } = self.enemy.0[place.row][place.column];
        match (is_shot, place == self.cursor) {
            (true, is_cursor) => {
                let (name, color) = if has_ship { (b'X', Red) } else { (b'o', Grey) };
                (name, if is_cursor { Mint } else { color })
            }
            (false, true) => (b'+', Sky),
            (false, false) => (b'~', Cyan),
        }
    }

    fn your_cell(&self, place: Place) -> (u8, Color) {
        match self.yours.0[place.row][place.column] {
            Cell { has_ship: true, is_shot: true } => (b'X', Red),
            Cell { is_shot: true, .. } => (b'o', Grey),
            Cell { has_ship: true, .. } => (b'S', Teal),
            Cell { .. } => (b'~', Cyan),
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Battleship");
        print!(in Green, "   enemy ");
        print!(in Red, "{}", self.enemy.hits());
        print!(in Green, "/17   you ");
        print!(in Yellow, "{}", self.yours.hits());
        print!(in Green, "/17\n\n");
        print!(in Grey, "   ENEMY            YOU\n");
        let spaced = |(name, color): (u8, Color)| [(name, color), (b' ', color)];
        for row in 0..SIZE {
            print!("   ");
            print_cells((0..SIZE).flat_map(|column| spaced(self.enemy_cell(at(row, column)))));
            print!("    ");
            print_cells((0..SIZE).flat_map(|column| spaced(self.your_cell(at(row, column)))));
            print!("\n");
        }
        print!("\n  ");
        if self.enemy.is_sunk() {
            print!(in Teal, "YOU WIN! Fleet destroyed. (r replay)");
        } else if self.yours.is_sunk() {
            print!(in Red, "DEFEAT - fleet sunk. (r replay)");
        } else {
            print!(in Green, "{}", self.message);
        }
        print!(in Green, "\n  arrows aim  space fire  r reset  q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = Game::new(&mut random);
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => game = Game::new(&mut random),
            _ if game.is_over() => continue,
            b' ' | ENTER | b'\r' => game.fire(&mut random),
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
