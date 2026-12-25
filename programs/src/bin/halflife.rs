#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{DOWN, LEFT, RIGHT, UP, pressed};
use ulib::sound::beep;
use ulib::{Random, clear, print, sleep_ms, uptime_ms};

const WIDTH: i32 = 40;
const HEIGHT: i32 = 11;
const MOST_CRABS: usize = 40;
const MOST_BULLETS: usize = 12;
const STEPS_PER_BULLET: u32 = 2;
const TICK_MS: u32 = 45;

struct Bullet {
    place: [i32; 2],
    direction: [i32; 2],
}

struct Game {
    you: [i32; 2],
    direction: [i32; 2],
    crabs: Vec<[i32; 2]>,
    bullets: Vec<Bullet>,
    health: u32,
    score: u64,
    last_step: u64,
    last_crab: u64,
}

fn moved(place: [i32; 2], direction: [i32; 2]) -> Option<[i32; 2]> {
    let [x, y] = [place[0] + direction[0], place[1] + direction[1]];
    ((0..WIDTH).contains(&x) && (0..HEIGHT).contains(&y)).then_some([x, y])
}

impl Game {
    fn new() -> Self {
        let now = uptime_ms();
        Self {
            you: [WIDTH / 2, HEIGHT / 2],
            direction: [0, -1],
            crabs: Vec::with_capacity(MOST_CRABS),
            bullets: Vec::with_capacity(MOST_BULLETS),
            health: 100,
            score: 0,
            last_step: now,
            last_crab: now,
        }
    }

    fn is_over(&self) -> bool {
        self.health == 0
    }

    fn add_crab(&mut self, random: &mut Random) {
        if self.crabs.len() == MOST_CRABS {
            return;
        }
        let edge = random.below(4);
        let place = random.below(if edge < 2 { HEIGHT } else { WIDTH } as u32) as i32;
        self.crabs.push([[0, place], [WIDTH - 1, place], [place, 0], [place, HEIGHT - 1]][edge as usize]);
    }

    fn bite(&mut self) {
        self.health = self.health.saturating_sub(20);
        beep(160, 80);
        if self.is_over() {
            beep(110, 400);
        }
    }

    fn meet_crab(&mut self, index: usize) -> bool {
        let is_met = self.crabs[index] == self.you;
        if is_met {
            self.crabs.swap_remove(index);
            self.bite();
        }
        is_met
    }

    fn move_crabs(&mut self) {
        let mut index = 0;
        while let Some(crab) = self.crabs.get_mut(index) {
            let away = [0, 1].map(|axis| self.you[axis] - crab[axis]);
            let axis = usize::from(away[0].abs() < away[1].abs());
            crab[axis] += if away[axis] > 0 { 1 } else { -1 };
            if !self.meet_crab(index) {
                index += 1;
            }
        }
    }

    fn move_bullet(&mut self, index: usize) -> bool {
        for _ in 0..STEPS_PER_BULLET {
            let Bullet { place, direction } = &mut self.bullets[index];
            let next = moved(*place, *direction);
            if let Some(crab) = next.and_then(|next| self.crabs.iter().position(|&crab| crab == next)) {
                self.crabs.swap_remove(crab);
                self.score += 1;
                beep(990, 25);
                return false;
            }
            let Some(next) = next else { return false };
            *place = next;
        }
        true
    }

    fn move_bullets(&mut self) {
        let mut index = 0;
        while index < self.bullets.len() {
            if self.move_bullet(index) {
                index += 1;
            } else {
                self.bullets.swap_remove(index);
            }
        }
    }

    fn fire(&mut self) {
        if self.bullets.len() < MOST_BULLETS {
            let place = [self.you[0] + self.direction[0], self.you[1] + self.direction[1]];
            self.bullets.push(Bullet { place, direction: self.direction });
            beep(1320, 15);
        }
    }

    fn walk(&mut self, direction: [i32; 2]) {
        self.direction = direction;
        let Some(place) = moved(self.you, direction) else { return };
        self.you = place;
        let mut index = 0;
        while index < self.crabs.len() {
            if !self.meet_crab(index) {
                index += 1;
            }
        }
    }

    fn step(&mut self, random: &mut Random) {
        let now = uptime_ms();
        self.move_bullets();
        let (step_ms, crab_ms) =
            (380u64.saturating_sub(self.score * 4).max(140), 1400u64.saturating_sub(self.score * 15).max(450));
        if now - self.last_step >= step_ms {
            self.move_crabs();
            self.last_step = now;
        }
        if now - self.last_crab >= crab_ms {
            self.add_crab(random);
            self.last_crab = now;
        }
    }

    fn cell(&self, x: i32, y: i32) -> (u8, Color) {
        let place = [x, y];
        if place == self.you {
            if self.is_over() { (b'X', Cyan) } else { (b'@', Violet) }
        } else if self.crabs.contains(&place) {
            (b'c', Red)
        } else if self.bullets.iter().any(|bullet| bullet.place == place) {
            (b'.', Sky)
        } else {
            (b' ', Grey)
        }
    }

    fn show(&self) {
        clear();
        print!(in Sky, "  BLACK MESA");
        print!(in Green, "  HEV ");
        ulib::set_color(if self.health > 40 { Teal } else { Red });
        print!("[{:10}] {}%", &"||||||||||"[..self.health.div_ceil(10) as usize], self.health);
        print!(in Green, "  kills ");
        print!(in Yellow, "{}\n\n", self.score);
        for y in 0..HEIGHT {
            print!("  ");
            print_cells((0..WIDTH).map(|x| self.cell(x, y)));
            print!("\n");
        }
        if self.is_over() {
            print!(in Red, "\n  FLATLINE. Score {}.  r restart  q quit", self.score);
        } else {
            print!(in Green, "\n  arrows move/aim  space fire  q quit");
        }
        print!(in Green, "\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = Game::new();
    game.show();
    loop {
        let mut has_acted = false;
        for key in pressed() {
            match key {
                b'q' | b'Q' => return,
                b'r' | b'R' if game.is_over() => {
                    game = Game::new();
                    game.show();
                    continue;
                }
                _ if game.is_over() => continue,
                UP => game.walk([0, -1]),
                DOWN => game.walk([0, 1]),
                LEFT => game.walk([-1, 0]),
                RIGHT => game.walk([1, 0]),
                b' ' => game.fire(),
                _ => continue,
            }
            has_acted = true;
        }
        if !game.is_over() {
            game.step(&mut random);
            game.show();
        } else if has_acted {
            game.show();
        }
        sleep_ms(TICK_MS);
    }
}

ulib::main!(run);
