#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, ESCAPE, LEFT, RIGHT, UP, poll_key};
use ulib::score::Score;
use ulib::time::seconds_today;
use ulib::{Random, clear, print, sleep_ms};

const WIDTH: usize = 43;
const HEIGHT: usize = 13;
const START: [usize; 2] = [1, 1];
const EXIT: [usize; 2] = [WIDTH - 2, HEIGHT - 2];
const WAYS: [[isize; 2]; 4] = [[0, -1], [0, 1], [-1, 0], [1, 0]];
const SECONDS_PER_DAY: i32 = 86_400;

struct Game {
    walls: [[bool; WIDTH]; HEIGHT],
    you: [usize; 2],
    has_won: bool,
    started: i32,
}

fn dig(random: &mut Random) -> [[bool; WIDTH]; HEIGHT] {
    let mut walls = [[true; WIDTH]; HEIGHT];
    walls[START[1]][START[0]] = false;
    let mut path = vec![START];
    while let Some(&[x, y]) = path.last() {
        let mut ways = WAYS;
        for last in (1..ways.len()).rev() {
            ways.swap(last, random.below(last as u32 + 1) as usize);
        }
        let place = |[across, down]: [isize; 2], steps| {
            let place = [x.checked_add_signed(across * steps)?, y.checked_add_signed(down * steps)?];
            ((1..WIDTH - 1).contains(&place[0]) && (1..HEIGHT - 1).contains(&place[1])).then_some(place)
        };
        let next =
            ways.into_iter().find_map(|way| Some([place(way, 1)?, place(way, 2).filter(|&[x, y]| walls[y][x])?]));
        match next {
            Some(opened) => {
                opened.into_iter().for_each(|[x, y]| walls[y][x] = false);
                path.push(opened[1]);
            }
            None => _ = path.pop(),
        }
    }
    walls
}

impl Game {
    fn new(random: &mut Random) -> Self {
        Self { walls: dig(random), you: START, has_won: false, started: seconds_today() }
    }

    fn walk(&mut self, [across, down]: [isize; 2], best: &mut Score) {
        let [x, y] = [self.you[0].wrapping_add_signed(across), self.you[1].wrapping_add_signed(down)];
        if self.walls.get(y).and_then(|row| row.get(x)) != Some(&false) {
            return;
        }
        self.you = [x, y];
        if self.you == EXIT {
            self.has_won = true;
            let seconds = (seconds_today() - self.started).rem_euclid(SECONDS_PER_DAY).max(1) as u32;
            best.lower_to(seconds);
        }
    }

    fn cell(&self, x: usize, y: usize) -> (u8, Color) {
        match [x, y] {
            place if place == self.you => (b'@', Yellow),
            EXIT => (b'E', Lime),
            _ if self.walls[y][x] => (b'#', Blue),
            _ => (b' ', Green),
        }
    }

    fn show(&self, best: &Score) {
        clear();
        let state = if self.has_won { "** solved! **" } else { "reach the lime E" };
        print!(in Grey, "  Maze   {state}   best: ");
        match best.best {
            0 => print!("--\n"),
            seconds => print!("{seconds}s\n"),
        }
        for y in 0..HEIGHT {
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!("\n");
        }
        print!(in Grey, " arrows move   n new maze   q quit\n");
        ulib::set_color(Green);
    }
}

fn run() {
    let mut random = Random::from_time(Random::USUAL_START);
    let mut best = Score::load("MAZE.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    loop {
        let Some(key) = poll_key() else {
            sleep_ms(20);
            continue;
        };
        match key {
            b'q' | ESCAPE => return,
            b'n' => game = Game::new(&mut random),
            _ if game.has_won => continue,
            UP => game.walk([0, -1], &mut best),
            DOWN => game.walk([0, 1], &mut best),
            LEFT => game.walk([-1, 0], &mut best),
            RIGHT => game.walk([1, 0], &mut best),
            _ => continue,
        }
        game.show(&best);
    }
}

ulib::main!(run);
