#![no_std]
#![no_main]

use programs::jewels::{Board, KINDS, fall, matches, random_jewel, take_out};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, ENTER, ESCAPE, LEFT, RIGHT, UP, poll_key};
use ulib::score::Score;
use ulib::{Random, clear, print, sleep_ms};

const SIZE: usize = 8;
const DIRECTIONS: [[isize; 2]; 2] = [[1, 0], [0, 1]];

struct Game {
    board: Board<SIZE, SIZE>,
    cursor: [usize; 2],
    is_holding: bool,
    score: u32,
    best: Score,
    message: &'static str,
    random: Random,
}

impl Game {
    fn new_board(&mut self) {
        self.fill();
        (self.cursor, self.is_holding, self.score, self.message) = ([0; 2], false, 0, "");
    }

    fn fill(&mut self) {
        loop {
            for (y, x) in (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (y, x))) {
                self.board[y][x] = loop {
                    let jewel = Some(random_jewel(&mut self.random));
                    let is_third_across = x >= 2 && self.board[y][x - 1] == jewel && self.board[y][x - 2] == jewel;
                    let is_third_down = y >= 2 && self.board[y - 1][x] == jewel && self.board[y - 2][x] == jewel;
                    if !is_third_across && !is_third_down {
                        break jewel;
                    }
                };
            }
            if self.has_move() {
                return;
            }
        }
    }

    fn swapped(&self, [x, y]: [usize; 2], [other_x, other_y]: [usize; 2]) -> Board<SIZE, SIZE> {
        let mut board = self.board;
        (board[y][x], board[other_y][other_x]) = (board[other_y][other_x], board[y][x]);
        board
    }

    fn has_move(&self) -> bool {
        let fits = |place, other: [usize; 2]| {
            other.iter().all(|&place| place < SIZE) && matches(&self.swapped(place, other), &DIRECTIONS).is_some()
        };
        (0..SIZE * SIZE)
            .map(|index| [index % SIZE, index / SIZE])
            .any(|[x, y]| fits([x, y], [x + 1, y]) || fits([x, y], [x, y + 1]))
    }

    fn clear_matches(&mut self) -> u32 {
        let mut steps = 0;
        while let Some(marked) = matches(&self.board, &DIRECTIONS) {
            steps += 1;
            self.score += take_out(&mut self.board, &marked) * 10 * steps;
            self.show();
            sleep_ms(90);
            fall(&mut self.board, || Some(random_jewel(&mut self.random)));
            self.show();
            sleep_ms(70);
        }
        steps
    }

    fn swap(&mut self, across: isize, down: isize) {
        self.is_holding = false;
        let [x, y] = self.cursor;
        let other = x.checked_add_signed(across).zip(y.checked_add_signed(down)).filter(|&(x, y)| x < SIZE && y < SIZE);
        let Some((other_x, other_y)) = other else {
            self.message = "edge - no swap";
            return;
        };
        let board = self.swapped(self.cursor, [other_x, other_y]);
        if matches(&board, &DIRECTIONS).is_none() {
            self.message = "no match";
            return;
        }
        self.board = board;
        self.show();
        sleep_ms(60);
        let steps = self.clear_matches();
        self.best.raise_to(self.score);
        self.message = if steps > 1 { "cascade!" } else { "match!" };
        if !self.has_move() {
            self.fill();
            self.message = "no moves - reshuffled";
        }
    }

    fn cell(&self, x: usize, y: usize) -> [(u8, Color); 3] {
        let (name, color) = self.board[y][x].map_or((b' ', Green), |jewel| KINDS[jewel]);
        if self.cursor != [x, y] {
            return [(b' ', color), (name, color), (b' ', color)];
        }
        let [left, right] = if self.is_holding { *b"()" } else { *b"[]" };
        [(left, White), (name, White), (right, White)]
    }

    fn show(&self) {
        clear();
        print!(in Grey, "  Gems   score {}   best {}\n\n", self.score, self.best.best);
        for y in 0..SIZE {
            print_cells((0..SIZE).flat_map(|x| self.cell(x, y)));
            print!("\n");
        }
        print!(in Green, "\n  arrows move, space grab+swap, n new, q quit");
        if !self.message.is_empty() {
            print!("\n  {}", self.message);
        }
    }

    fn act_on(&mut self, key: u8) -> bool {
        let [x, y] = &mut self.cursor;
        match (key, self.is_holding) {
            (b'n', _) => self.new_board(),
            (UP, true) => self.swap(0, -1),
            (DOWN, true) => self.swap(0, 1),
            (LEFT, true) => self.swap(-1, 0),
            (RIGHT, true) => self.swap(1, 0),
            (b' ' | ENTER, true) => (self.is_holding, self.message) = (false, ""),
            (UP, false) => *y = y.saturating_sub(1),
            (DOWN, false) => *y = (*y + 1).min(SIZE - 1),
            (LEFT, false) => *x = x.saturating_sub(1),
            (RIGHT, false) => *x = (*x + 1).min(SIZE - 1),
            (b' ' | ENTER, false) => (self.is_holding, self.message) = (true, "swap with an arrow"),
            _ => return false,
        }
        true
    }
}

fn run() {
    let random = Random::from_uptime();
    let mut game = Game {
        board: [[None; SIZE]; SIZE],
        cursor: [0; 2],
        is_holding: false,
        score: 0,
        best: Score::load("GEMS.HI"),
        message: "",
        random,
    };
    game.new_board();
    game.show();
    loop {
        match poll_key() {
            None => sleep_ms(20),
            Some(b'q' | ESCAPE) => return,
            Some(key) => {
                if game.act_on(key) {
                    game.show();
                }
            }
        }
    }
}

ulib::main!(run);
