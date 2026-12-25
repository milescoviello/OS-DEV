#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, pressed};
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, sleep_ms, uptime_ms};

const WIDTH: usize = 34;
const HEIGHT: usize = 12;
const START: (usize, usize) = (HEIGHT - 1, WIDTH / 2);
const MIDDLE: usize = 5;
const STEP_MS: u64 = 180;
const TICK_MS: u32 = 20;

struct Game {
    lanes: [[bool; WIDTH]; HEIGHT],
    frog: (usize, usize),
    lives: u32,
    score: u32,
    message: &'static str,
}

fn is_road(row: usize) -> bool {
    !matches!(row, 0 | MIDDLE | 11)
}

fn new_lane(random: &mut Random) -> [bool; WIDTH] {
    let gap = 4 + random.below(4) as usize;
    let len = 2 + random.below(2) as usize;
    let start = random.below(gap as u32) as usize;
    core::array::from_fn(|column| column.checked_sub(start).is_some_and(|column| column % (len + gap) < len))
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let lanes = core::array::from_fn(|row| if is_road(row) { new_lane(random) } else { [false; WIDTH] });
        Self { lanes, frog: START, lives: 3, score: 0, message: "Hop up! (arrows)" }
    }

    fn is_over(&self) -> bool {
        self.lives == 0
    }

    fn move_cars(&mut self) {
        for (row, lane) in self.lanes.iter_mut().enumerate().filter(|(row, _)| is_road(*row)) {
            if row % 2 == 1 { lane.rotate_right(1) } else { lane.rotate_left(1) }
        }
    }

    fn look_for_car(&mut self, best: &mut Score) {
        let (row, column) = self.frog;
        if !self.lanes[row][column] {
            return;
        }
        self.lives -= 1;
        beep(150, 150);
        if self.is_over() {
            self.message = "Game over.  (r replay)";
            best.raise_to(self.score);
            beep(110, 300);
        } else {
            self.frog = START;
            self.message = "Squashed! hop up";
        }
    }

    fn hop(&mut self, key: u8, best: &mut Score) {
        let (row, column) = &mut self.frog;
        match key {
            UP => *row = row.saturating_sub(1),
            DOWN => *row = (*row + 1).min(HEIGHT - 1),
            LEFT => *column = column.saturating_sub(1),
            RIGHT => *column = (*column + 1).min(WIDTH - 1),
            _ => {}
        }
        if *row > 0 {
            return self.look_for_car(best);
        }
        self.score += 10;
        beep(880, 80);
        beep(1320, 80);
        self.frog = START;
        self.message = "Made it! +10";
    }

    fn cell(&self, row: usize, column: usize) -> (u8, Color) {
        match row {
            _ if self.frog == (row, column) => (b'@', Teal),
            0 => (b'=', Teal),
            _ if self.lanes[row][column] => (b'#', if row % 2 == 1 { Yellow } else { Coral }),
            _ if is_road(row) => (b'.', Grey),
            _ => (b':', Red),
        }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "  Frogger");
        print!(in Green, "   score ");
        print!(in Red, "{}", self.score);
        print!(in Green, "  hi ");
        print!(in Sky, "{}", best.best);
        print!(in Green, "  lives ");
        print!(in Red, "{}\n", self.lives);
        for row in 0..HEIGHT {
            print!("  ");
            print_cells((0..WIDTH).map(|column| self.cell(row, column)));
            print!("\n");
        }
        ulib::set_color(if self.is_over() { Red } else { Green });
        print!("  {}", self.message);
        print!(in Green, "   r reset  q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("FROGGER.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    let mut last = uptime_ms();
    loop {
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' => {
                    game = Game::new(&mut random);
                    last = uptime_ms();
                }
                _ if game.is_over() => continue,
                _ => game.hop(key, &mut best),
            }
            game.show(&best);
        }
        let now = uptime_ms();
        if !game.is_over() && now - last >= STEP_MS {
            game.move_cars();
            game.look_for_car(&mut best);
            game.show(&best);
            last = now;
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
