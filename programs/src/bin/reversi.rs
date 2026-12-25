#![no_std]
#![no_main]

use programs::board::{Place, at, framed};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{clear, print};

const SIZE: usize = 8;
const DIRECTIONS: [[isize; 2]; 8] = [[-1, -1], [-1, 0], [-1, 1], [0, -1], [0, 1], [1, -1], [1, 0], [1, 1]];
const WORTH: [[i32; SIZE]; SIZE] = [
    [120, -20, 20, 5, 5, 20, -20, 120],
    [-20, -40, -5, -5, -5, -5, -40, -20],
    [20, -5, 15, 3, 3, 15, -5, 20],
    [5, -5, 3, 3, 3, 3, -5, 5],
    [5, -5, 3, 3, 3, 3, -5, 5],
    [20, -5, 15, 3, 3, 15, -5, 20],
    [-20, -40, -5, -5, -5, -5, -40, -20],
    [120, -20, 20, 5, 5, 20, -20, 120],
];
const YOUR_MOVE: &str = "Your move (* = legal)";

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
        let mut board = [[None; SIZE]; SIZE];
        (board[3][3], board[4][4]) = (Some(Player::Computer), Some(Player::Computer));
        (board[3][4], board[4][3]) = (Some(Player::You), Some(Player::You));
        Self { board, cursor: at(2, 3), is_over: false, message: YOUR_MOVE }
    }

    fn run_length(&self, place: Place, [down, across]: [isize; 2], player: Player) -> usize {
        let places = (1..).map_while(|step| place.away([down * step, across * step], [SIZE; 2]));
        let mut owners = places.map(|place| self.board[place.row][place.column]);
        let turned = owners.by_ref().position(|owner| owner.is_none_or(|owner| owner == player));
        let after = place.away([down, across].map(|step| step * (turned.unwrap_or(0) as isize + 1)), [SIZE; 2]);
        turned.filter(|_| after.is_some_and(|place| self.board[place.row][place.column] == Some(player))).unwrap_or(0)
    }

    fn gain(&self, place: Place, player: Player) -> usize {
        if self.board[place.row][place.column].is_some() {
            return 0;
        }
        DIRECTIONS.into_iter().map(|direction| self.run_length(place, direction, player)).sum()
    }

    fn put(&mut self, place: Place, player: Player) {
        let runs = DIRECTIONS.map(|direction| self.run_length(place, direction, player));
        self.board[place.row][place.column] = Some(player);
        for ([down, across], run) in DIRECTIONS.into_iter().zip(runs) {
            for step in 1..=run as isize {
                if let Some(turned) = place.away([down * step, across * step], [SIZE; 2]) {
                    self.board[turned.row][turned.column] = Some(player);
                }
            }
        }
    }

    fn moves(&self, player: Player) -> impl Iterator<Item = (Place, usize)> {
        Place::all(SIZE, SIZE).map(move |place| (place, self.gain(place, player))).filter(|&(_, gain)| gain > 0)
    }

    fn can_move(&self, player: Player) -> bool {
        self.moves(player).next().is_some()
    }

    fn count(&self, player: Player) -> usize {
        self.board.as_flattened().iter().filter(|owner| **owner == Some(player)).count()
    }

    fn move_computer(&mut self) {
        let first_best = |best: Option<(i32, Place)>, (place, gain): (Place, usize)| {
            let value = WORTH[place.row][place.column] + gain as i32;
            if best.is_none_or(|(most, _)| value > most) { Some((value, place)) } else { best }
        };
        if let Some((_, place)) = self.moves(Player::Computer).fold(None, first_best) {
            self.put(place, Player::Computer);
        }
        beep(440, 30);
    }

    fn end(&mut self) {
        let (yours, computers) = (self.count(Player::You), self.count(Player::Computer));
        self.is_over = true;
        self.message = match yours.cmp(&computers) {
            core::cmp::Ordering::Greater => "You WIN!  (r to replay)",
            core::cmp::Ordering::Less => "AI wins.  (r to replay)",
            core::cmp::Ordering::Equal => "Draw.  (r to replay)",
        };
        beep(if yours >= computers { 880 } else { 196 }, 180);
    }

    fn answer(&mut self) {
        loop {
            match (self.can_move(Player::You), self.can_move(Player::Computer)) {
                (false, false) => return self.end(),
                (_, false) => {
                    self.message = "AI passes - your move";
                    return;
                }
                (_, true) => self.move_computer(),
            }
            if self.can_move(Player::You) {
                self.message = YOUR_MOVE;
                return;
            }
        }
    }

    fn cell(&self, place: Place) -> (u8, Color) {
        match self.board[place.row][place.column] {
            Some(Player::You) => (b'O', Red),
            Some(Player::Computer) => (b'X', Yellow),
            None if !self.is_over && self.gain(place, Player::You) > 0 => (b'*', Teal),
            None => (b'.', Grey),
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Reversi");
        print!(in Green, "    O=");
        print!(in Red, "{}", self.count(Player::You));
        print!(in Green, "  X=");
        print!(in Yellow, "{}", self.count(Player::Computer));
        print!(in Green, "\n\n");
        for row in 0..SIZE {
            print!("   ");
            print_cells((0..SIZE).map(|column| at(row, column)).flat_map(|place| {
                let (name, color) = self.cell(place);
                framed(name, color, self.cursor == place)
            }));
            print!("\n");
        }
        print!(in Green, "\n  {}\n  arrows move  space place  r reset  q quit\n", self.message);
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
                if game.gain(game.cursor, Player::You) == 0 {
                    continue;
                }
                game.put(game.cursor, Player::You);
                game.answer();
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
