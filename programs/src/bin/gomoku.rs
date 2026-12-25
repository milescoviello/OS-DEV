#![no_std]
#![no_main]

use programs::board::{COMPUTER, Place, YOU, at, framed};
use ulib::Color::*;
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{clear, print};

const SIZE: usize = 11;
const DIRECTIONS: [[isize; 2]; 4] = [[0, 1], [1, 0], [1, 1], [1, -1]];
const WINNING_RUN: i32 = 5;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    You,
    Computer,
}

struct Game {
    board: [[Option<Player>; SIZE]; SIZE],
    cursor: Place,
    is_over: bool,
    message: &'static str,
}

impl Game {
    fn new() -> Self {
        let cursor = at(SIZE / 2, SIZE / 2);
        Self { board: [[None; SIZE]; SIZE], cursor, is_over: false, message: "Your move (X)" }
    }

    fn cell(&mut self, place: Place) -> &mut Option<Player> {
        &mut self.board[place.row][place.column]
    }

    fn longest_run(&self, place: Place, player: Player) -> i32 {
        let count = |[down, across]: [isize; 2]| {
            let places = (1..).map_while(|step| place.away([down * step, across * step], [SIZE; 2]));
            places.take_while(|place| self.board[place.row][place.column] == Some(player)).count() as i32
        };
        let runs = DIRECTIONS.map(|[down, across]| 1 + count([down, across]) + count([-down, -across]));
        runs.into_iter().fold(0, i32::max)
    }

    fn value(&self, place: Place) -> i32 {
        let worth = |player| match self.longest_run(place, player) {
            WINNING_RUN.. => 100_000,
            run => run * run,
        };
        let off_middle = |index: usize| (2 * index as i32 - (SIZE as i32 - 1)).abs();
        let nearness = SIZE as i32 - off_middle(place.row) - off_middle(place.column);
        worth(Player::Computer) * 4 + worth(Player::You) * 5 + nearness
    }

    fn free_places(&self) -> impl Iterator<Item = Place> {
        Place::all(SIZE, SIZE).filter(|place| self.board[place.row][place.column].is_none())
    }

    fn move_computer(&mut self) {
        let wins = |place: &Place| self.longest_run(*place, Player::Computer) >= WINNING_RUN;
        let first_best = |best: Option<(i32, Place)>, place: Place| {
            let value = self.value(place);
            if best.is_none_or(|(most, _)| value > most) { Some((value, place)) } else { best }
        };
        let winning = self.free_places().find(wins);
        let place = winning.or_else(|| self.free_places().fold(None, first_best).map(|(_, place)| place));
        self.message = "Your move (X)";
        let Some(place) = place else { return };
        *self.cell(place) = Some(Player::Computer);
        if winning.is_some() {
            (self.is_over, self.message) = (true, "CPU wins.  (r replay)");
            beep(165, 250);
        }
    }

    fn play(&mut self) {
        let place = self.cursor;
        *self.cell(place) = Some(Player::You);
        if self.longest_run(place, Player::You) >= WINNING_RUN {
            (self.is_over, self.message) = (true, "You WIN!  (r replay)");
            beep(880, 150);
            beep(1320, 150);
        } else if self.free_places().next().is_none() {
            (self.is_over, self.message) = (true, "Draw.  (r replay)");
        } else {
            self.move_computer();
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "  Gomoku");
        print!(in Green, "   you=");
        print!(in Red, "X");
        print!(in Green, " cpu=");
        print!(in Yellow, "O");
        print!(in Green, "   five in a row\n");
        for row in 0..SIZE {
            print!("  ");
            print_cells((0..SIZE).flat_map(|column| {
                let (name, color) = match self.board[row][column] {
                    Some(Player::You) => YOU,
                    Some(Player::Computer) => COMPUTER,
                    None => (b'.', Grey),
                };
                framed(name, color, self.cursor == at(row, column))
            }));
            print!("\n");
        }
        print!(in Green, "  {}\n  arrows move  space place  r reset  q quit\n", self.message);
    }
}

fn run() {
    let mut game = Game::new();
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => game = Game::new(),
            _ if game.is_over => continue,
            b' ' | ENTER | b'\r' => {
                let cursor = game.cursor;
                if game.cell(cursor).is_some() {
                    continue;
                }
                game.play();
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
