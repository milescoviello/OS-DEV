#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, pressed, wants_another_game};
use ulib::score::Score;
use ulib::{Random, clear, print, sleep_ms};

const WIDTH: usize = 10;
const HEIGHT: usize = 16;
const SHAPES: [(u16, Color); 7] = [
    (0x00F0, Cyan),
    (0x0660, Yellow),
    (0x0270, Violet),
    (0x0360, Lime),
    (0x0630, Red),
    (0x0470, Blue),
    (0x0170, Orange),
];
const TICK_MS: u32 = 40;
const TICKS_PER_STEP: u32 = 5;

#[derive(Clone, Copy)]
struct Piece {
    mask: u16,
    color: Color,
    x: i32,
    y: i32,
}

impl Piece {
    fn cells(self) -> impl Iterator<Item = (i32, i32)> {
        (0..16).filter(move |bit| self.mask >> bit & 1 != 0).map(move |bit| (self.x + bit % 4, self.y + bit / 4))
    }

    fn turned(self) -> Self {
        let turned = |bit: i32| 1 << (bit % 4 * 4 + 3 - bit / 4);
        let mask = (0..16).filter(|bit| self.mask >> bit & 1 != 0).fold(0, |mask, bit| mask | turned(bit));
        Self { mask, ..self }
    }

    fn moved(self, x: i32, y: i32) -> Self {
        Self { x: self.x + x, y: self.y + y, ..self }
    }
}

type Board = [[Option<Color>; WIDTH]; HEIGHT];

struct Game {
    board: Board,
    piece: Piece,
    score: u32,
    lines: u32,
    is_over: bool,
}

fn place(x: i32, y: i32) -> Option<(usize, usize)> {
    Some((usize::try_from(x).ok().filter(|&x| x < WIDTH)?, usize::try_from(y).ok().filter(|&y| y < HEIGHT)?))
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let piece = Piece { mask: 0, color: Green, x: 0, y: 0 };
        let mut game = Self { board: [[None; WIDTH]; HEIGHT], piece, score: 0, lines: 0, is_over: false };
        game.start_piece(random);
        game
    }

    fn fits(&self, piece: Piece) -> bool {
        piece.cells().all(|(x, y)| match place(x, y) {
            Some((x, y)) => self.board[y][x].is_none(),
            None => y < 0 && (0..WIDTH as i32).contains(&x),
        })
    }

    fn start_piece(&mut self, random: &mut Random) {
        let (mask, color) = SHAPES[random.below(SHAPES.len() as u32) as usize];
        self.piece = Piece { mask, color, x: 3, y: -1 };
        self.is_over |= !self.fits(self.piece);
    }

    fn try_piece(&mut self, piece: Piece) -> bool {
        let fits = self.fits(piece);
        if fits {
            self.piece = piece;
        }
        fits
    }

    fn step(&mut self, random: &mut Random, best: &mut Score) {
        if self.try_piece(self.piece.moved(0, 1)) {
            return;
        }
        for (x, y) in self.piece.cells().filter_map(|(x, y)| place(x, y)) {
            self.board[y][x] = Some(self.piece.color);
        }
        let mut cleared = 0;
        for y in 0..HEIGHT {
            if self.board[y].iter().all(Option::is_some) {
                self.board[..=y].rotate_right(1);
                self.board[0] = [None; WIDTH];
                cleared += 1;
            }
        }
        if cleared > 0 {
            self.lines += cleared;
            self.score += cleared * cleared * 100;
            best.raise_to(self.score);
        }
        self.start_piece(random);
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Grey, "TETRIS  score {}  lines {}  best {}\n", self.score, self.lines, best.best);
        let mut board = self.board;
        for (x, y) in self.piece.cells().filter_map(|(x, y)| place(x, y)) {
            board[y][x] = Some(self.piece.color);
        }
        for (y, row) in board.iter().enumerate() {
            let cells = row.iter().map(|cell| cell.map_or((b' ', Grey), |color| (b'#', color)));
            print_cells([(b'|', Grey)].into_iter().chain(cells).chain([(b'|', Grey)]));
            if y < HEIGHT - 1 {
                print!("\n");
            }
        }
        ulib::set_color(Green);
    }
}

fn play(random: &mut Random, best: &mut Score) -> bool {
    let mut game = Game::new(random);
    let mut ticks = 0;
    loop {
        for key in pressed() {
            let piece = game.piece;
            match key {
                b'q' => return false,
                LEFT => _ = game.try_piece(piece.moved(-1, 0)),
                RIGHT => _ = game.try_piece(piece.moved(1, 0)),
                UP => _ = game.try_piece(piece.turned()),
                DOWN => game.step(random, best),
                b' ' => {
                    while game.try_piece(game.piece.moved(0, 1)) {}
                    game.step(random, best);
                }
                _ => {}
            }
            if game.is_over {
                break;
            }
            game.show(best);
        }
        if game.is_over {
            break;
        }
        ticks += 1;
        if ticks == TICKS_PER_STEP {
            ticks = 0;
            game.step(random, best);
            game.show(best);
        }
        sleep_ms(TICK_MS);
    }
    game.show(best);
    print!("\n GAME OVER - any key to retry, q to quit\n");
    wants_another_game()
}

fn run() {
    let mut random = Random::from_time(Random::USUAL_START);
    let mut best = Score::load("TETRIS.HI");
    while play(&mut random, &mut best) {}
}

ulib::main!(run);
