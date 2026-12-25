#![no_std]
#![no_main]

use programs::board::{Place, at};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::wait_for_key;
use ulib::sound::beep;
use ulib::{clear, print};

const ROWS: usize = 6;
const COLUMNS: usize = 7;
const DIRECTIONS: [[isize; 2]; 4] = [[0, 1], [1, 0], [1, 1], [1, -1]];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    You,
    Computer,
}

#[derive(Clone, Copy)]
struct Board([[Option<Player>; COLUMNS]; ROWS]);

impl Board {
    fn with(mut self, column: usize, player: Player) -> Option<Self> {
        let cell = self.0.iter_mut().rev().map(|row| &mut row[column]).find(|cell| cell.is_none())?;
        *cell = Some(player);
        Some(self)
    }

    fn is_full(&self) -> bool {
        self.0[0].iter().all(Option::is_some)
    }

    fn has_won(&self, player: Player) -> bool {
        let is_line = |start: Place, [down, across]: [isize; 2]| {
            (0..4).all(|step| {
                let place = start.away([down * step, across * step], [ROWS, COLUMNS]);
                place.is_some_and(|Place { row, column }| self.0[row][column] == Some(player))
            })
        };
        Place::all(ROWS, COLUMNS).any(|start| DIRECTIONS.into_iter().any(|direction| is_line(start, direction)))
    }

    fn computers_column(&self) -> Option<usize> {
        const BEST_FIRST: [usize; COLUMNS] = [3, 2, 4, 1, 5, 0, 6];
        let wins = |player| {
            (0..COLUMNS).find(move |&column| self.with(column, player).is_some_and(|board| board.has_won(player)))
        };
        wins(Player::Computer)
            .or_else(|| wins(Player::You))
            .or_else(|| BEST_FIRST.into_iter().find(|&column| self.0[0][column].is_none()))
    }

    fn cell(&self, Place { row, column }: Place) -> [(u8, Color); 3] {
        let (name, color) = match self.0[row][column] {
            Some(Player::You) => (b'O', Red),
            Some(Player::Computer) => (b'X', Yellow),
            None => (b'.', Grey),
        };
        [(b' ', color), (name, color), (b' ', color)]
    }

    fn show(&self, message: &str) {
        clear();
        print!(in Cyan, "\n  Connect Four");
        print!(in Green, "    you=O   AI=X\n\n");
        for row in 0..ROWS {
            print!("   ");
            print_cells((0..COLUMNS).flat_map(|column| self.cell(at(row, column))));
            print!("\n");
        }
        print!(in Grey, "    1  2  3  4  5  6  7\n");
        print!(in Green, "\n  {message}\n  1-7 drop   r reset   q quit\n");
    }
}

fn play(board: &mut Board, column: usize) -> Option<(bool, &'static str)> {
    const DRAW: (bool, &str) = (true, "Draw.   (r to replay)");
    *board = board.with(column, Player::You)?;
    if board.has_won(Player::You) {
        beep(880, 150);
        return Some((true, "You WIN!   (r to replay)"));
    }
    if board.is_full() {
        return Some(DRAW);
    }
    *board = board.with(board.computers_column()?, Player::Computer)?;
    if board.has_won(Player::Computer) {
        beep(196, 220);
        return Some((true, "AI wins.   (r to replay)"));
    }
    Some(if board.is_full() { DRAW } else { (false, START) })
}

const EMPTY: Board = Board([[None; COLUMNS]; ROWS]);
const START: &str = "Your move (drop 1-7)";

fn run() {
    let (mut board, mut is_over) = (EMPTY, false);
    board.show(START);
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => {
                (board, is_over) = (EMPTY, false);
                board.show(START);
            }
            key @ b'1'..=b'7' if !is_over => {
                if let Some((ends, message)) = play(&mut board, (key - b'1').into()) {
                    is_over = ends;
                    board.show(message);
                }
            }
            _ => {}
        }
    }
}

ulib::main!(run);
