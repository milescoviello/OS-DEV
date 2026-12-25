#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::keys::{DOWN, LEFT, RIGHT, UP, wait_for_key};
use ulib::score::Score;
use ulib::{Random, clear, print};

const SIZE: usize = 4;
const GOAL: u32 = 2048;

type Board = [[u32; SIZE]; SIZE];

struct Game {
    board: Board,
    score: u32,
    has_won: bool,
}

fn slide(line: [u32; SIZE]) -> ([u32; SIZE], u32) {
    let (mut out, mut len, mut score, mut is_joined) = ([0; SIZE], 0, 0, true);
    for tile in line.into_iter().filter(|&tile| tile > 0) {
        if !is_joined && out[len - 1] == tile {
            out[len - 1] *= 2;
            score += out[len - 1];
            is_joined = true;
        } else {
            out[len] = tile;
            len += 1;
            is_joined = false;
        }
    }
    (out, score)
}

fn turned(board: Board) -> Board {
    core::array::from_fn(|row| core::array::from_fn(|column| board[column][row]))
}

fn mirrored(board: Board) -> Board {
    board.map(|mut row| {
        row.reverse();
        row
    })
}

fn moved(board: Board, key: u8) -> Option<(Board, u32)> {
    let mut score = 0;
    let mut slide_all = |board: Board| {
        board.map(|row| {
            let (row, more) = slide(row);
            score += more;
            row
        })
    };
    let board = match key {
        LEFT => slide_all(board),
        RIGHT => mirrored(slide_all(mirrored(board))),
        UP => turned(slide_all(turned(board))),
        DOWN => turned(mirrored(slide_all(mirrored(turned(board))))),
        _ => return None,
    };
    Some((board, score))
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut game = Self { board: [[0; SIZE]; SIZE], score: 0, has_won: false };
        game.add_tile(random);
        game.add_tile(random);
        game
    }

    fn add_tile(&mut self, random: &mut Random) {
        let free = self.board.as_flattened().iter().filter(|&&tile| tile == 0).count();
        if free == 0 {
            return;
        }
        let chosen = random.below(free as u32) as usize;
        if let Some(tile) = self.board.as_flattened_mut().iter_mut().filter(|tile| **tile == 0).nth(chosen) {
            *tile = if random.below(10) == 0 { 4 } else { 2 };
        }
    }

    fn can_move(&self) -> bool {
        [LEFT, RIGHT, UP, DOWN].iter().any(|&key| moved(self.board, key).is_some_and(|(board, _)| board != self.board))
    }

    fn play(&mut self, key: u8, random: &mut Random, best: &mut Score) -> bool {
        let Some((board, score)) = moved(self.board, key) else { return false };
        if board != self.board {
            self.has_won |= board.as_flattened().contains(&GOAL) && !self.board.as_flattened().contains(&GOAL);
            self.board = board;
            self.score += score;
            self.add_tile(random);
            best.raise_to(self.score);
        }
        true
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Grey, "  2048   score {}   best {}\n\n", self.score, best.best);
        for row in self.board {
            for tile in row {
                ulib::set_color(color(tile));
                if tile == 0 { print!("     .") } else { print!("{tile:6}") }
            }
            print!("\n");
        }
        print!(in Green, "\n  arrows to move, q to quit");
        if self.has_won {
            print!("\n  you reached 2048!");
        } else if !self.can_move() {
            print!("\n  game over - any key to retry, q to quit");
        }
    }
}

fn color(tile: u32) -> Color {
    const COLORS: [Color; 11] = [Green, White, Yellow, Orange, Coral, Red, Pink, Violet, Blue, Cyan, Teal];
    let step = if tile == 0 { 0 } else { tile.ilog2() as usize };
    COLORS.get(step).copied().unwrap_or(Lime)
}

fn run() {
    let mut random = Random::new(88_172_645);
    let mut best = Score::load("2048.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    loop {
        let key = wait_for_key();
        if key == b'q' {
            return;
        }
        if !game.has_won && !game.can_move() {
            game = Game::new(&mut random);
        } else if !game.play(key, &mut random, &mut best) {
            continue;
        }
        game.show(&best);
    }
}

ulib::main!(run);
