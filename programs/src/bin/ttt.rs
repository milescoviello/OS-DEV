#![no_std]
#![no_main]

use ulib::Color::*;
use ulib::keys::wait_for_key;
use ulib::sound::beep;
use ulib::{clear, print};

const LINES: [[usize; 3]; 8] = [[0, 1, 2], [3, 4, 5], [6, 7, 8], [0, 3, 6], [1, 4, 7], [2, 5, 8], [0, 4, 8], [2, 4, 6]];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    You,
    Computer,
}

#[derive(Clone, Copy)]
struct Board([Option<Player>; 9]);

impl Board {
    fn winner(&self) -> Option<Player> {
        LINES.into_iter().find_map(|line| {
            let [a, b, c] = line.map(|cell| self.0[cell]);
            a.filter(|_| a == b && b == c)
        })
    }

    fn is_full(&self) -> bool {
        self.0.iter().all(Option::is_some)
    }

    fn moves(self, player: Player) -> impl Iterator<Item = (usize, Self)> {
        (0..self.0.len()).filter(move |&cell| self.0[cell].is_none()).map(move |cell| {
            let mut next = self;
            next.0[cell] = Some(player);
            (cell, next)
        })
    }

    fn value(&self, player: Player, depth: i32) -> i32 {
        match self.winner() {
            Some(Player::Computer) => return 10 - depth,
            Some(Player::You) => return depth - 10,
            None => {}
        }
        let values = |other| self.moves(player).map(move |(_, board)| board.value(other, depth + 1));
        match player {
            Player::Computer => values(Player::You).max().unwrap_or(0),
            Player::You => values(Player::Computer).min().unwrap_or(0),
        }
    }

    fn computers_move(&self) -> Option<Self> {
        let first_best = |best: Option<(i32, Self)>, (_, board): (usize, Self)| {
            let value = board.value(Player::You, 1);
            if best.is_none_or(|(most, _)| value > most) { Some((value, board)) } else { best }
        };
        self.moves(Player::Computer).fold(None, first_best).map(|(_, board)| board)
    }

    fn print_cell(&self, cell: usize) {
        match self.0[cell] {
            Some(Player::You) => print!(in Yellow, " X "),
            Some(Player::Computer) => print!(in Red, " O "),
            None => print!(in Grey, " {} ", cell + 1),
        }
        ulib::set_color(Green);
    }
}

#[derive(Default)]
struct Scores {
    won: u32,
    drawn: u32,
    lost: u32,
}

fn show(board: &Board, scores: &Scores, message: &str) {
    clear();
    print!(in Cyan, "\n  Tic-Tac-Toe");
    print!(in Green, "    you=X   AI=O\n\n");
    for row in 0..3 {
        print!("       ");
        board.print_cell(row * 3);
        print!("|");
        board.print_cell(row * 3 + 1);
        print!("|");
        board.print_cell(row * 3 + 2);
        print!("\n");
        if row < 2 {
            print!("       ---+---+---\n");
        }
    }
    let Scores { won, drawn, lost } = scores;
    print!("\n  won {won}   drew {drawn}   lost {lost}\n  {message}\n  1-9 play    r reset    q quit\n");
}

fn play(board: &mut Board, cell: usize, scores: &mut Scores) -> &'static str {
    const DRAW: &str = "Draw.   (r to replay)";
    board.0[cell] = Some(Player::You);
    if board.winner().is_some() {
        scores.won += 1;
        beep(880, 120);
        return "You WIN!   (r to replay)";
    }
    *board = board.computers_move().unwrap_or(*board);
    if board.winner().is_some() {
        scores.lost += 1;
        beep(196, 220);
        return "AI wins.   (r to replay)";
    }
    if board.is_full() {
        scores.drawn += 1;
        return DRAW;
    }
    "Your move!"
}

fn run() {
    let (mut board, mut scores) = (Board([None; 9]), Scores::default());
    show(&board, &scores, "Your move!");
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => {
                board = Board([None; 9]);
                show(&board, &scores, "New game - your move!");
            }
            key @ b'1'..=b'9' if board.winner().is_none() => {
                let cell = usize::from(key - b'1');
                if board.0[cell].is_none() {
                    let message = play(&mut board, cell, &mut scores);
                    show(&board, &scores, message);
                }
            }
            _ => {}
        }
    }
}

ulib::main!(run);
