#![no_std]
#![no_main]

use programs::jewels::{Board, KINDS, fall, matches, random_jewel, take_out};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, ESCAPE, LEFT, RIGHT, UP, pressed};
use ulib::score::Score;
use ulib::{Random, clear, print, sleep_ms};

const COLUMNS: usize = 6;
const ROWS: usize = 13;
const PIECE: usize = 3;
const DIRECTIONS: [[isize; 2]; 4] = [[1, 0], [0, 1], [1, 1], [1, -1]];
const CLEARED_PER_LEVEL: u32 = 15;
const TICK_MS: u32 = 40;

struct Game {
    board: Board<COLUMNS, ROWS>,
    piece: [usize; PIECE],
    x: usize,
    y: usize,
    score: u32,
    cleared: u32,
    is_over: bool,
    message: &'static str,
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let board = [[None; COLUMNS]; ROWS];
        let mut game = Self { board, piece: [0; PIECE], x: 0, y: 0, score: 0, cleared: 0, is_over: false, message: "" };
        game.start_piece(random);
        game
    }

    fn start_piece(&mut self, random: &mut Random) {
        (self.x, self.y) = (COLUMNS / 2, 0);
        self.piece = core::array::from_fn(|_| random_jewel(random));
        self.is_over = !self.fits(Some(self.x), self.y);
    }

    fn fits(&self, x: Option<usize>, y: usize) -> bool {
        let is_free =
            |x: usize| self.board.get(y..y + PIECE).is_some_and(|rows| rows.iter().all(|row| row[x].is_none()));
        x.filter(|&x| x < COLUMNS).is_some_and(is_free)
    }

    fn try_column(&mut self, x: Option<usize>) {
        if let Some(x) = x.filter(|_| self.fits(x, self.y)) {
            self.x = x;
        }
    }

    fn level(&self) -> u32 {
        self.cleared / CLEARED_PER_LEVEL
    }

    fn ticks_per_step(&self) -> u32 {
        12u32.saturating_sub(self.level()).max(2)
    }

    fn put(&self, board: &mut Board<COLUMNS, ROWS>) {
        self.piece.iter().zip(&mut board[self.y..]).for_each(|(&jewel, row)| row[self.x] = Some(jewel));
    }

    fn step(&mut self, random: &mut Random, best: &mut Score) {
        if self.fits(Some(self.x), self.y + 1) {
            self.y += 1;
            return;
        }
        let mut board = self.board;
        self.put(&mut board);
        self.board = board;
        let mut steps = 0;
        while let Some(marked) = matches(&self.board, &DIRECTIONS) {
            let count = take_out(&mut self.board, &marked);
            steps += 1;
            self.score += count * 10 * steps;
            self.cleared += count;
            self.show(best);
            sleep_ms(110);
            fall(&mut self.board, || None);
            self.show(best);
            sleep_ms(80);
        }
        best.raise_to(self.score);
        self.message = ["", "match!", "cascade!"][steps.min(2) as usize];
        self.start_piece(random);
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Grey, "Columns  sc {}  lv {}  hi {}\n", self.score, self.level() + 1, best.best);
        let mut board = self.board;
        if !self.is_over {
            self.put(&mut board);
        }
        for (y, row) in board.iter().enumerate() {
            let pair = |(name, color): (u8, Color)| [(name, color), (b' ', color)];
            let cells = row.iter().flat_map(|cell| pair(cell.map_or((b' ', Grey), |jewel| KINDS[jewel])));
            print_cells([(b'|', Grey)].into_iter().chain(cells).chain([(b'|', Grey)]));
            if y < ROWS - 1 {
                print!("\n");
            }
        }
        if self.is_over {
            return print!(in Green, "\n GAME OVER - n new, q quit");
        }
        print!(in Green, "\n arrows move/drop, space rotate, n/q");
        if !self.message.is_empty() {
            print!("  ");
            print!(in White, "{}", self.message);
            ulib::set_color(Green);
        }
    }
}

fn run() {
    let mut random = Random::from_uptime();
    let mut best = Score::load("COLUMNS.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    let mut ticks = 0;
    loop {
        for key in pressed() {
            match key {
                b'q' | ESCAPE => return,
                b'n' => game = Game::new(&mut random),
                _ if game.is_over => continue,
                LEFT => game.try_column(game.x.checked_sub(1)),
                RIGHT => game.try_column(Some(game.x + 1)),
                DOWN => {
                    game.step(&mut random, &mut best);
                    ticks = 0;
                }
                UP | b' ' => game.piece.rotate_right(1),
                _ => continue,
            }
            if game.is_over {
                break;
            }
            game.show(&best);
        }
        if !game.is_over {
            ticks += 1;
            if ticks >= game.ticks_per_step() {
                ticks = 0;
                game.step(&mut random, &mut best);
                game.show(&best);
            }
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
