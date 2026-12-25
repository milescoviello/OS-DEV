#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{UP, pressed};
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, sleep_ms, uptime_ms};

const WIDTH: i32 = 40;
const HEIGHT: i32 = 12;
const BIRD: i32 = 8;
const STEPS_PER_ROW: i32 = 8;
const GAP: i32 = 5;
const PIPES: usize = 4;
const PIPE_MS: u64 = 1100;
const TICK_MS: u32 = 80;

#[derive(Clone, Copy)]
struct Pipe {
    x: i32,
    gap: i32,
}

impl Pipe {
    fn is_wall(self, y: i32) -> bool {
        !(self.gap..self.gap + GAP).contains(&y)
    }
}

struct Game {
    height: i32,
    speed: i32,
    pipes: [Option<Pipe>; PIPES],
    score: u32,
    is_over: bool,
    has_started: bool,
    last_pipe: u64,
}

impl Game {
    fn new() -> Self {
        Self {
            height: HEIGHT / 2 * STEPS_PER_ROW,
            speed: 0,
            pipes: [None; PIPES],
            score: 0,
            is_over: false,
            has_started: false,
            last_pipe: uptime_ms(),
        }
    }

    fn row(&self) -> i32 {
        self.height / STEPS_PER_ROW
    }

    fn step(&mut self, flaps: bool, random: &mut Random, best: &mut Score) {
        if flaps {
            self.speed = -STEPS_PER_ROW - STEPS_PER_ROW / 2;
        }
        self.speed += 2;
        self.height += self.speed;
        let row = self.row();
        self.is_over = !(0..HEIGHT).contains(&row);
        for pipe in &mut self.pipes {
            *pipe = pipe.map(|pipe| Pipe { x: pipe.x - 1, ..pipe }).filter(|pipe| pipe.x >= 0);
            match pipe {
                Some(pipe) if pipe.x == BIRD && pipe.is_wall(row) => self.is_over = true,
                Some(pipe) if pipe.x == BIRD => self.score += 1,
                _ => {}
            }
        }
        let now = uptime_ms();
        if now - self.last_pipe >= PIPE_MS {
            if let Some(free) = self.pipes.iter_mut().find(|pipe| pipe.is_none()) {
                *free = Some(Pipe { x: WIDTH - 1, gap: 1 + random.below((HEIGHT - GAP - 2) as u32) as i32 });
            }
            self.last_pipe = now;
        }
        if self.is_over {
            best.raise_to(self.score);
            beep(160, 200);
        }
    }

    fn cell(&self, x: i32, y: i32) -> (u8, Color) {
        if (x, y) == (BIRD, self.row()) {
            return if self.is_over { (b'X', Red) } else { (b'>', Sky) };
        }
        let is_wall = self.pipes.iter().flatten().any(|pipe| pipe.x == x && pipe.is_wall(y));
        if is_wall { (b'|', Teal) } else { (b' ', Grey) }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "\n  Flappy");
        print!(in Green, "     score ");
        print!(in Yellow, "{}", self.score);
        print!(in Green, "   hi ");
        print!(in Sky, "{}", best.best);
        print!("\n\n");
        for y in 0..HEIGHT {
            print!("  ");
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!("\n");
        }
        if self.is_over {
            print!(in Red, "  CRASH! score {}   r restart  q quit", self.score);
        } else {
            let help = if self.has_started { "Space flap   q quit" } else { "press Space to start  (Space flaps)" };
            print!(in Green, "  {help}");
        }
        print!(in Green, "\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("FLAPPY.HI");
    let mut game = Game::new();
    game.show(&best);
    loop {
        let mut flaps = false;
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' if game.is_over => {
                    game = Game::new();
                    game.show(&best);
                }
                b' ' | UP if !game.is_over => (flaps, game.has_started) = (true, true),
                _ => {}
            }
        }
        if !game.is_over && game.has_started {
            game.step(flaps, &mut random, &mut best);
            game.show(&best);
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
