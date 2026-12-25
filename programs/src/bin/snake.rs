#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, pressed, wants_another_game};
use ulib::score::Score;
use ulib::{Random, clear, print, sleep_ms};

const WIDTH: i32 = 40;
const HEIGHT: i32 = 14;
const TICK_MS: u32 = 110;

struct Game {
    body: VecDeque<[i32; 2]>,
    direction: [i32; 2],
    food: [i32; 2],
    score: u32,
}

fn random_place(random: &mut Random) -> [i32; 2] {
    [WIDTH, HEIGHT].map(|size| random.below(size as u32) as i32)
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let body = (0..3).map(|index| [WIDTH / 2 - index, HEIGHT / 2]).collect();
        Self { body, direction: [1, 0], food: random_place(random), score: 0 }
    }

    fn turn(&mut self, [across, down]: [i32; 2]) {
        if self.direction != [-across, -down] {
            self.direction = [across, down];
        }
    }

    /// The tail makes room in the same step, unless the snake grows.
    fn step(&mut self, random: &mut Random, best: &mut Score) -> bool {
        let [x, y] = [0, 1].map(|axis| self.body[0][axis] + self.direction[axis]);
        let eats = [x, y] == self.food;
        let tail = self.body.pop_back().filter(|_| eats);
        self.body.extend(tail);
        let is_inside = (0..WIDTH).contains(&x) && (0..HEIGHT).contains(&y);
        if !is_inside || self.body.contains(&[x, y]) {
            return false;
        }
        self.body.push_front([x, y]);
        if eats {
            self.score += 10;
            best.raise_to(self.score);
            self.food = random_place(random);
        }
        true
    }

    fn cell(&self, x: i32, y: i32) -> (u8, Color) {
        match self.body.iter().position(|&place| place == [x, y]) {
            Some(0) => (b'@', Yellow),
            Some(_) => (b'o', Lime),
            None if self.food == [x, y] => (b'*', Red),
            None => (b' ', Green),
        }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Grey, "  snake   score {}   best {}\n", self.score, best.best);
        for y in 0..HEIGHT {
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!("\n");
        }
        ulib::set_color(Green);
    }
}

fn play(random: &mut Random, best: &mut Score) -> bool {
    let mut game = Game::new(random);
    loop {
        for key in pressed() {
            match key {
                UP => game.turn([0, -1]),
                DOWN => game.turn([0, 1]),
                LEFT => game.turn([-1, 0]),
                RIGHT => game.turn([1, 0]),
                b'q' => return false,
                _ => {}
            }
        }
        let tail = game.body.back().copied();
        if !game.step(random, best) {
            if game.body.back().copied() != tail {
                game.body.extend(tail);
            }
            break;
        }
        game.show(best);
        sleep_ms(TICK_MS);
    }
    game.show(best);
    print!("GAME OVER - any key to retry, q to quit\n");
    wants_another_game()
}

fn run() {
    let mut random = Random::new(Random::USUAL_START);
    let mut best = Score::load("SNAKE.HI");
    while play(&mut random, &mut best) {}
}

ulib::main!(run);
