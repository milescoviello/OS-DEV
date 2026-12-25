#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{LEFT, RIGHT, pressed, wants_another_game};
use ulib::score::Score;
use ulib::{clear, print, sleep_ms};

const WIDTH: i32 = 40;
const HEIGHT: i32 = 14;
const ROWS: [Color; 3] = [Red, Orange, Yellow];
const PADDLE: i32 = 7;
const TICK_MS: u32 = 90;

struct Game {
    bricks: [[bool; WIDTH as usize]; ROWS.len()],
    paddle: i32,
    ball: [i32; 2],
    speed: [i32; 2],
    lives: u32,
    score: u32,
}

enum Turn {
    Goes,
    Lost,
    Won,
}

impl Game {
    fn new() -> Self {
        let bricks = [[true; WIDTH as usize]; ROWS.len()];
        Self { bricks, paddle: (WIDTH - PADDLE) / 2, ball: [0; 2], speed: [0; 2], lives: 3, score: 0 }
    }

    fn serve(&mut self) {
        (self.ball, self.speed) = ([WIDTH / 2, HEIGHT - 2], [1, -1]);
    }

    fn turn_back(&mut self, axis: usize) -> i32 {
        self.speed[axis] = -self.speed[axis];
        self.ball[axis] + self.speed[axis]
    }

    fn brick(&mut self, x: i32, y: i32) -> Option<&mut bool> {
        let row = self.bricks.get_mut(usize::try_from(y).ok()?)?;
        row.get_mut(usize::try_from(x).ok()?).filter(|brick| **brick)
    }

    fn step(&mut self) -> Turn {
        let [mut x, mut y] = [0, 1].map(|axis| self.ball[axis] + self.speed[axis]);
        if !(0..WIDTH).contains(&x) {
            x = self.turn_back(0);
        }
        if y < 0 {
            y = self.turn_back(1);
        }
        if let Some(brick) = self.brick(x, y) {
            *brick = false;
            self.score += ROWS.len() as u32 - y as u32;
            y = self.turn_back(1);
            if !self.bricks.as_flattened().contains(&true) {
                return Turn::Won;
            }
        }
        if y >= HEIGHT - 1 {
            let hit = x - self.paddle;
            if !(0..PADDLE).contains(&hit) {
                return Turn::Lost;
            }
            y = self.turn_back(1);
            if hit < 2 {
                self.speed[0] = -1;
            } else if hit > PADDLE - 3 {
                self.speed[0] = 1;
            }
        }
        self.ball = [x, y];
        Turn::Goes
    }

    fn cell(&self, x: i32, y: i32) -> (u8, Color) {
        if self.ball == [x, y] {
            return (b'o', White);
        }
        if y == HEIGHT - 1 && (0..PADDLE).contains(&(x - self.paddle)) {
            return (b'=', Cyan);
        }
        match ROWS.get(y as usize) {
            Some(&color) if self.bricks[y as usize][x as usize] => (b'#', color),
            _ => (b' ', Green),
        }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Grey, "BREAKOUT  lives {}  score {}  best {}\n", self.lives, self.score, best.best);
        for y in 0..HEIGHT {
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!(in Green, "\n");
        }
    }
}

fn play(best: &mut Score) -> bool {
    let mut game = Game::new();
    game.serve();
    game.show(best);
    let message = loop {
        for key in pressed() {
            match key {
                b'q' => return false,
                LEFT => game.paddle = (game.paddle - 1).max(0),
                RIGHT => game.paddle = (game.paddle + 1).min(WIDTH - PADDLE),
                _ => {}
            }
        }
        match game.step() {
            Turn::Goes => {
                game.show(best);
                sleep_ms(TICK_MS);
            }
            Turn::Won => break " YOU WIN! any key to replay, q quit\n",
            Turn::Lost => {
                game.lives -= 1;
                if game.lives == 0 {
                    break " GAME OVER - any key to retry, q quit\n";
                }
                game.serve();
                game.show(best);
            }
        }
    };
    best.raise_to(game.score);
    game.show(best);
    print!("{message}");
    wants_another_game()
}

fn run() {
    let mut best = Score::load("BREAKOUT.HI");
    while play(&mut best) {}
}

ulib::main!(run);
