#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{LEFT, RIGHT, pressed};
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, sleep_ms, uptime_ms};

const WIDTH: i32 = 40;
const HEIGHT: i32 = 12;
const ROWS: usize = 3;
const COLUMNS: usize = 8;
const FIRE_MS: u64 = 900;
const TICK_MS: u32 = 45;
const HAS_HIT: i32 = -9;

struct Game {
    invaders: [[bool; COLUMNS]; ROWS],
    corner: [i32; 2],
    direction: i32,
    you: i32,
    shot: Option<[i32; 2]>,
    bombs: [Option<[i32; 2]>; 6],
    score: u32,
    lives: u32,
    has_ended: bool,
    is_saved: bool,
    last_step: u64,
    last_bomb: u64,
}

impl Game {
    fn new() -> Self {
        let now = uptime_ms();
        Self {
            invaders: [[true; COLUMNS]; ROWS],
            corner: [2, 1],
            direction: 1,
            you: WIDTH / 2,
            shot: None,
            bombs: [None; 6],
            score: 0,
            lives: 3,
            has_ended: false,
            is_saved: false,
            last_step: now,
            last_bomb: now,
        }
    }

    fn count(&self) -> u64 {
        self.invaders.as_flattened().iter().filter(|is_alive| **is_alive).count() as u64
    }

    fn has_won(&self) -> bool {
        self.count() == 0
    }

    fn place(&self, row: usize, column: usize) -> [i32; 2] {
        [self.corner[0] + column as i32 * 2, self.corner[1] + row as i32]
    }

    fn invader_at(&self, place: [i32; 2]) -> Option<(usize, usize)> {
        let mut all = (0..ROWS).flat_map(|row| (0..COLUMNS).map(move |column| (row, column)));
        all.find(|&(row, column)| self.invaders[row][column] && self.place(row, column) == place)
    }

    fn move_shot(&mut self) {
        let Some([x, y]) = self.shot.map(|[x, y]| [x, y - 1]) else { return };
        self.shot = (y >= 0).then_some([x, y]);
        let Some((row, column)) = self.shot.and_then(|place| self.invader_at(place)) else { return };
        self.shot = None;
        self.invaders[row][column] = false;
        self.score += 10;
        beep(990, 25);
        if self.has_won() {
            self.has_ended = true;
            beep(1320, 200);
        }
    }

    /// A bomb that has hit stays in the list for one more step.
    fn move_bombs(&mut self) {
        for bomb in &mut self.bombs {
            *bomb = bomb.map(|[x, y]| [x, y + 1]);
            if *bomb == Some([self.you, HEIGHT - 1]) {
                self.lives = self.lives.saturating_sub(1);
                beep(150, 120);
                *bomb = Some([HAS_HIT, HEIGHT - 1]);
                self.has_ended |= self.lives == 0;
            }
            *bomb = bomb.filter(|[_, y]| *y < HEIGHT);
        }
    }

    fn move_invaders(&mut self) {
        let alive = |(row, column): (usize, usize)| self.invaders[row][column].then(|| self.place(row, column));
        let places = (0..ROWS).flat_map(|row| (0..COLUMNS).map(move |column| (row, column))).filter_map(alive);
        let edges = places.fold(None, |edges, [x, y]| {
            let (left, right, bottom) = edges.unwrap_or((x, x, y));
            Some((left.min(x), right.max(x), bottom.max(y)))
        });
        let Some((left, right, bottom)) = edges else { return };
        if self.direction > 0 && right + 1 >= WIDTH - 1 || self.direction < 0 && left - 1 <= 0 {
            self.corner[1] += 1;
            self.direction = -self.direction;
        } else {
            self.corner[0] += self.direction;
        }
        self.has_ended |= bottom + 1 >= HEIGHT - 1;
    }

    fn drop_bomb(&mut self, random: &mut Random) {
        const TRIES: u32 = 8;
        if self.has_won() || self.bombs.iter().all(Option::is_some) {
            return;
        }
        let place = (0..TRIES).find_map(|_| {
            let column = random.below(COLUMNS as u32) as usize;
            let row = (0..ROWS).rev().find(|&row| self.invaders[row][column])?;
            Some(self.place(row, column))
        });
        if let Some(free) = self.bombs.iter_mut().find(|bomb| bomb.is_none()) {
            *free = place.map(|[x, y]| [x, y + 1]);
        }
    }

    fn step(&mut self, random: &mut Random) {
        let now = uptime_ms();
        self.move_shot();
        self.move_bombs();
        if now - self.last_step >= 250 + self.count() * 12 {
            self.move_invaders();
            self.last_step = now;
        }
        if now - self.last_bomb >= FIRE_MS {
            self.drop_bomb(random);
            self.last_bomb = now;
        }
    }

    fn cell(&self, x: i32, y: i32) -> (u8, Color) {
        let place = [x, y];
        if place == [self.you, HEIGHT - 1] {
            (b'^', Violet)
        } else if self.bombs.contains(&Some(place)) {
            (b'!', Red)
        } else if self.shot == Some(place) {
            (b'|', Sky)
        } else if self.invader_at(place).is_some() {
            (b'W', Teal)
        } else {
            (b' ', Green)
        }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "\n  Space Invaders");
        print!(in Green, "  score ");
        print!(in Yellow, "{}", self.score);
        print!(in Green, "  hi ");
        print!(in Sky, "{}", best.best);
        print!(in Green, "  lives ");
        print!(in Red, "{}\n\n", self.lives);
        for y in 0..HEIGHT {
            print!("  ");
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!("\n");
        }
        match (self.has_ended, self.has_won()) {
            (false, _) => print!(in Green, "  left/right move   space fire"),
            (true, true) => print!(in Teal, "  EARTH SAVED!  (r replay)"),
            (true, false) => print!(in Red, "  Game over.  (r replay)"),
        }
        print!(in Green, "\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("SPACEINV.HI");
    let mut game = Game::new();
    game.show(&best);
    loop {
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' => {
                    game = Game::new();
                    game.show(&best);
                }
                _ if game.has_ended => {}
                LEFT => game.you = (game.you - 1).max(0),
                RIGHT => game.you = (game.you + 1).min(WIDTH - 1),
                b' ' if game.shot.is_none() => game.shot = Some([game.you, HEIGHT - 2]),
                _ => {}
            }
        }
        if !game.has_ended {
            game.step(&mut random);
            game.show(&best);
        } else if !game.is_saved {
            game.is_saved = true;
            best.raise_to(game.score);
            game.show(&best);
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
