#![no_std]
#![no_main]

use ulib::console::write;
use ulib::keys::{DOWN, UP, pressed};
use ulib::sound::beep;
use ulib::{clear, print, sleep_ms};

const WIDTH: i32 = 40;
const HEIGHT: i32 = 16;
const PADDLE: i32 = 4;
const WINNING_SCORE: u32 = 7;
const TICK_MS: u32 = 70;

struct Game {
    paddles: [i32; 2],
    scores: [u32; 2],
    ball: [i32; 2],
    speed: [i32; 2],
    is_over: bool,
}

const YOU: usize = 0;
const COMPUTER: usize = 1;

impl Game {
    fn new() -> Self {
        let mut game =
            Self { paddles: [(HEIGHT - PADDLE) / 2; 2], scores: [0; 2], ball: [0; 2], speed: [0; 2], is_over: false };
        game.serve(1);
        game
    }

    fn serve(&mut self, direction: i32) {
        self.ball = [WIDTH / 2, HEIGHT / 2];
        self.speed = [direction, if (WIDTH + HEIGHT) / 2 % 2 != 0 { 1 } else { -1 }];
    }

    fn move_paddle(&mut self, by: i32) {
        self.paddles[YOU] = (self.paddles[YOU] + by).clamp(1, HEIGHT - 1 - PADDLE);
    }

    fn is_at_paddle(&self, side: usize, y: i32) -> bool {
        (0..PADDLE).contains(&(y - self.paddles[side]))
    }

    fn win_point(&mut self, side: usize, tone: (u32, u32), direction: i32) {
        self.scores[side] += 1;
        if self.scores[side] >= WINNING_SCORE {
            self.is_over = true;
            beep(tone.0, tone.1);
        } else {
            self.serve(direction);
        }
    }

    fn step(&mut self) {
        let paddle = self.paddles[COMPUTER];
        let middle = paddle + PADDLE / 2;
        if middle < self.ball[1] && paddle + PADDLE < HEIGHT - 1 {
            self.paddles[COMPUTER] += 1;
        } else if middle > self.ball[1] && paddle > 1 {
            self.paddles[COMPUTER] -= 1;
        }
        let [mut x, mut y] = [0, 1].map(|axis| self.ball[axis] + self.speed[axis]);
        if y <= 1 {
            (y, self.speed[1]) = (1, 1);
        }
        if y >= HEIGHT - 2 {
            (y, self.speed[1]) = (HEIGHT - 2, -1);
        }
        if x <= 1 {
            if !self.is_at_paddle(YOU, y) {
                return self.win_point(COMPUTER, (196, 250), 1);
            }
            let bend = (y - (self.paddles[YOU] + PADDLE / 2)).signum();
            (x, self.speed) = (1, [1, (self.speed[1] + bend).clamp(-1, 1)]);
            beep(660, 15);
        } else if x >= WIDTH - 2 {
            if !self.is_at_paddle(COMPUTER, y) {
                return self.win_point(YOU, (1046, 180), -1);
            }
            (x, self.speed[0]) = (WIDTH - 2, -1);
            beep(660, 15);
        }
        self.ball = [x, y];
    }

    fn cell(&self, x: i32, y: i32) -> u8 {
        match x {
            0 if self.is_at_paddle(YOU, y) => b'|',
            _ if x == WIDTH - 1 && self.is_at_paddle(COMPUTER, y) => b'|',
            _ if self.ball == [x, y] => b'O',
            _ if y == 0 || y == HEIGHT - 1 => b'-',
            _ if x == WIDTH / 2 => b':',
            _ => b' ',
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Pong");
        print!(in Green, "     you ");
        print!(in Red, "{}", self.scores[YOU]);
        print!(in Green, "  -  ");
        print!(in Yellow, "{}", self.scores[COMPUTER]);
        print!(in Green, " cpu\n\n");
        for y in 0..HEIGHT {
            print!("  ");
            write(&core::array::from_fn::<u8, { WIDTH as usize }, _>(|x| self.cell(x as i32, y)));
            print!("\n");
        }
        print!("\n  ");
        if self.is_over {
            let winner = if self.scores[YOU] > self.scores[COMPUTER] { "You WIN!" } else { "CPU wins." };
            print!(in Teal, "{winner}  (r replay)");
            print!(in Green, "\n");
        } else {
            print!("up/down move   r reset   q quit\n");
        }
    }
}

fn run() {
    let mut game = Game::new();
    game.show();
    loop {
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' => {
                    game = Game::new();
                    game.show();
                }
                UP | b'w' | b'W' => game.move_paddle(-1),
                DOWN | b's' | b'S' => game.move_paddle(1),
                _ => {}
            }
        }
        if !game.is_over {
            game.step();
            game.show();
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
