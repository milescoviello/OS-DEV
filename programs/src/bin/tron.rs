#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, pressed};
use ulib::sound::beep;
use ulib::{clear, print, sleep_ms, uptime_ms};

const WIDTH: usize = 40;
const HEIGHT: usize = 15;
const STEP_MS: u64 = 90;
const TICK_MS: u32 = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Cycle {
    x: i32,
    y: i32,
    direction: [i32; 2],
}

impl Cycle {
    fn next(self) -> Self {
        Self { x: self.x + self.direction[0], y: self.y + self.direction[1], ..self }
    }

    fn is_at(self, x: usize, y: usize) -> bool {
        (self.x, self.y) == (x as i32, y as i32)
    }
}

const YOU: usize = 0;
const COMPUTER: usize = 1;
const COLORS: [Color; 2] = [Violet, Coral];

struct Game {
    trails: [[Option<usize>; WIDTH]; HEIGHT],
    cycles: [Cycle; 2],
    is_over: bool,
    message: &'static str,
}

impl Game {
    fn new() -> Self {
        let cycle = |x, direction| Cycle { x, y: HEIGHT as i32 / 2, direction };
        let cycles = [cycle(6, [1, 0]), cycle(WIDTH as i32 - 7, [-1, 0])];
        let mut game = Self { trails: [[None; WIDTH]; HEIGHT], cycles, is_over: false, message: "Arrows steer" };
        [YOU, COMPUTER].into_iter().for_each(|side| game.go(side, cycles[side]));
        game
    }

    fn trail(&mut self, cycle: Cycle) -> Option<&mut Option<usize>> {
        self.trails.get_mut(usize::try_from(cycle.y).ok()?)?.get_mut(usize::try_from(cycle.x).ok()?)
    }

    fn is_free(&mut self, cycle: Cycle) -> bool {
        self.trail(cycle).is_some_and(|trail| trail.is_none())
    }

    fn go(&mut self, side: usize, to: Cycle) {
        self.cycles[side] = to;
        if let Some(trail) = self.trail(to) {
            *trail = Some(side);
        }
    }

    fn steer(&mut self, direction: [i32; 2]) {
        let current = self.cycles[YOU].direction;
        if !self.is_over && (current[0] == 0) != (direction[0] == 0) {
            self.cycles[YOU].direction = direction;
        }
    }

    fn steer_computer(&mut self) {
        let cycle = self.cycles[COMPUTER];
        let [x, y] = cycle.direction;
        let ways = [[x, y], [-y, x], [y, -x]].map(|direction| Cycle { direction, ..cycle });
        if let Some(way) = ways.into_iter().find(|way| self.is_free(way.next())) {
            self.cycles[COMPUTER] = way;
        }
    }

    fn step(&mut self) {
        self.steer_computer();
        let next = self.cycles.map(Cycle::next);
        let meet = (next[YOU].x, next[YOU].y) == (next[COMPUTER].x, next[COMPUTER].y);
        let crashed = next.map(|cycle| !self.is_free(cycle) || meet);
        if crashed.contains(&true) {
            let has_won = !crashed[YOU];
            self.is_over = true;
            self.message = match crashed {
                [true, true] => "Crash - a draw!  (r replay)",
                [false, _] => "CPU crashed - you WIN!  (r replay)",
                [true, false] => "You crashed.  (r replay)",
            };
            beep(if has_won { 988 } else { 165 }, 200);
        }
        for side in [YOU, COMPUTER].into_iter().filter(|&side| !crashed[side]) {
            self.go(side, next[side]);
        }
    }

    fn cell(&self, x: usize, y: usize) -> (u8, Color) {
        match self.trails[y][x] {
            Some(side) if self.cycles[side].is_at(x, y) => (b'@', Mint),
            Some(side) => (b'o', COLORS[side]),
            None => (b'.', Grey),
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Tron");
        print!(in Violet, "  you");
        print!(in Green, " vs ");
        print!(in Coral, "cpu\n\n");
        for y in 0..HEIGHT {
            print!(in Green, "   ");
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!("\n");
        }
        print!(in Green, "\n  {}\n  r reset   q quit\n", self.message);
    }
}

fn run() {
    let mut game = Game::new();
    game.show();
    let mut last = uptime_ms();
    loop {
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' => {
                    game = Game::new();
                    game.show();
                    last = uptime_ms();
                }
                UP => game.steer([0, -1]),
                DOWN => game.steer([0, 1]),
                LEFT => game.steer([-1, 0]),
                RIGHT => game.steer([1, 0]),
                _ => {}
            }
        }
        let now = uptime_ms();
        if !game.is_over && now - last >= STEP_MS {
            game.step();
            game.show();
            last = now;
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
