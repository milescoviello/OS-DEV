#![no_std]
#![no_main]

use core::f32::consts::PI;

use draw::{Rect, Surface};
use programs::trig::{cos, sin};
use ulib::keys::{RawKeys, place};
use ulib::sound::beep;
use ulib::time::sleep_until_frame_ends;
use ulib::{Canvas, Random, canvas, uptime_ms};

const SIZE: [f32; 2] = [320.0, 200.0];
const SHOTS: usize = 8;
const ROCKS: usize = 40;
const SHOT_FRAMES: u32 = 70;
const SHOT_MS: u64 = 160;
const FRAME_MS: u64 = 16;
const TURN: f32 = 0.13;
const UP: f32 = -PI / 2.0;

const NIGHT: u32 = 0x05070D;
const ROCK: u32 = 0xB0B0C0;
const SHOT: u32 = 0xFFFF66;
const SHIP: u32 = 0xFFFFFF;
const BURNING_SHIP: u32 = 0x66DDFF;
const LIFE: u32 = 0x88FF88;

#[derive(Clone, Copy)]
struct Body {
    place: [f32; 2],
    speed: [f32; 2],
}

impl Body {
    fn go(&mut self) {
        for axis in 0..2 {
            let mut place = self.place[axis] + self.speed[axis];
            if place < 0.0 {
                place += SIZE[axis];
            }
            if place >= SIZE[axis] {
                place -= SIZE[axis];
            }
            self.place[axis] = place;
        }
    }

    fn is_near(&self, other: &Self, radius: i32) -> bool {
        let [x, y] = [0, 1].map(|axis| self.place[axis] - other.place[axis]);
        x * x + y * y < (radius * radius) as f32
    }
}

#[derive(Clone, Copy)]
struct Rock {
    body: Body,
    size: usize,
}

impl Rock {
    fn radius(&self) -> i32 {
        [5, 9, 16][self.size - 1]
    }
}

struct Game {
    ship: Body,
    angle: f32,
    shots: [Option<(Body, u32)>; SHOTS],
    rocks: [Option<Rock>; ROCKS],
    lives: u32,
    wave: usize,
    next_shot: u64,
}

fn fraction(random: &mut Random) -> f32 {
    (random.number() & 0xFFFF) as f32 / 65536.0
}

fn direction(angle: f32) -> [f32; 2] {
    [cos(angle), sin(angle)]
}

const SHIP_AT_START: Body = Body { place: [SIZE[0] / 2.0, SIZE[1] / 2.0], speed: [0.0; 2] };

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut game = Self {
            ship: SHIP_AT_START,
            angle: UP,
            shots: [None; SHOTS],
            rocks: [None; ROCKS],
            lives: 3,
            wave: 1,
            next_shot: 0,
        };
        game.add_rocks(4, random);
        game
    }

    fn put_ship_back(&mut self) {
        (self.ship, self.angle) = (SHIP_AT_START, UP);
    }

    fn add_rocks(&mut self, count: usize, random: &mut Random) {
        self.rocks = [None; ROCKS];
        for rock in self.rocks.iter_mut().take(count) {
            let mut place = SIZE.map(|size| fraction(random) * size);
            let is_near_ship =
                |axis: usize| place[axis] > SIZE[axis] / 2.0 - 40.0 && place[axis] < SIZE[axis] / 2.0 + 40.0;
            if is_near_ship(0) && is_near_ship(1) {
                place[0] = 10.0;
            }
            let angle = fraction(random) * 2.0 * PI;
            let speed = 0.4 + fraction(random);
            *rock = Some(Rock { body: Body { place, speed: direction(angle).map(|part| part * speed) }, size: 3 });
        }
    }

    fn split(&mut self, index: usize, random: &mut Random) {
        let Some(rock) = self.rocks[index] else { return };
        beep([520, 300, 180][rock.size - 1], 30);
        if rock.size > 1 {
            for free in self.rocks.iter_mut().filter(|rock| rock.is_none()).take(2) {
                let angle = fraction(random) * 2.0 * PI;
                let speed = 0.6 + fraction(random) * 1.2;
                let speed = direction(angle).map(|part| part * speed);
                *free = Some(Rock { body: Body { speed, ..rock.body }, size: rock.size - 1 });
            }
        }
        self.rocks[index] = None;
    }

    fn fire(&mut self, now: u64) {
        let Some(free) = self.shots.iter_mut().find(|shot| shot.is_none()) else { return };
        let ahead = direction(self.angle);
        let place = [0, 1].map(|axis| self.ship.place[axis] + ahead[axis] * 8.0);
        let speed = [0, 1].map(|axis| ahead[axis] * 4.5 + self.ship.speed[axis]);
        *free = Some((Body { place, speed }, SHOT_FRAMES));
        self.next_shot = now + SHOT_MS;
        beep(1400, 15);
    }

    fn move_shots(&mut self, random: &mut Random) {
        for index in 0..SHOTS {
            let Some((mut shot, frames)) = self.shots[index] else { continue };
            shot.go();
            let is_hit = |rock: &Option<Rock>| rock.is_some_and(|rock| shot.is_near(&rock.body, rock.radius()));
            let hit = self.rocks.iter().position(is_hit);
            self.shots[index] = (frames > 1 && hit.is_none()).then_some((shot, frames - 1));
            if let Some(rock) = hit {
                self.split(rock, random);
            }
        }
    }

    fn move_rocks(&mut self) {
        for rock in self.rocks.iter_mut().flatten() {
            rock.body.go();
            if self.ship.is_near(&rock.body, rock.radius() + 6) {
                self.lives -= 1;
                beep(120, 200);
                if self.lives > 0 {
                    self.put_ship_back();
                }
                return;
            }
        }
    }

    fn step(&mut self, turns: [bool; 2], is_burning: bool, fires: bool, now: u64, random: &mut Random) {
        if turns[0] {
            self.angle -= TURN;
        }
        if turns[1] {
            self.angle += TURN;
        }
        if is_burning {
            let ahead = direction(self.angle);
            self.ship.speed = [0, 1].map(|axis| self.ship.speed[axis] + ahead[axis] * 0.18);
        }
        self.ship.speed = self.ship.speed.map(|part| part * 0.992);
        self.ship.go();
        if fires && now >= self.next_shot {
            self.fire(now);
        }
        self.move_shots(random);
        let has_rocks = self.rocks.iter().any(Option::is_some);
        self.move_rocks();
        if !has_rocks {
            self.wave += 1;
            self.put_ship_back();
            self.add_rocks(3 + self.wave, random);
            beep(880, 80);
            beep(1175, 80);
        }
    }

    fn draw(&self, surface: &mut Surface, is_burning: bool) {
        surface.fill(Rect::EVERYTHING, NIGHT);
        for rock in self.rocks.iter().flatten() {
            draw_rock(surface, rock.body.place, rock.radius());
        }
        for (shot, _) in self.shots.iter().flatten() {
            let [x, y] = shot.place.map(|part| part as i32);
            surface.fill(Rect::new(x, y, 2, 1), SHOT);
        }
        if self.lives > 0 {
            draw_ship(surface, self.ship.place, self.angle, if is_burning { BURNING_SHIP } else { SHIP });
        }
        (0..self.lives).for_each(|life| draw_ship(surface, [(12 + life * 14) as f32, 12.0], UP, LIFE));
    }
}

fn draw_ship(surface: &mut Surface, [x, y]: [f32; 2], angle: f32, color: u32) {
    let corner = |angle: f32, length: f32| [(x + cos(angle) * length) as i32, (y + sin(angle) * length) as i32];
    let [nose, left, right] = [corner(angle, 8.0), corner(angle + 2.5, 7.0), corner(angle - 2.5, 7.0)];
    [[nose, left], [nose, right], [left, right]]
        .into_iter()
        .for_each(|[from, to]| surface.thin_line_with_late_steps(from, to, color));
}

fn draw_rock(surface: &mut Surface, [x, y]: [f32; 2], radius: i32) {
    let corner = |number: u32| {
        let angle = number as f32 * (2.0 * PI / 8.0);
        [(x + cos(angle) * radius as f32) as i32, (y + sin(angle) * radius as f32) as i32]
    };
    (0..8).for_each(|number| surface.thin_line_with_late_steps(corner(number), corner(number + 1), ROCK));
    surface.thin_line_with_late_steps(corner(8), corner(0), ROCK);
}

fn run() -> Result<(), canvas::Error> {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let keys = RawKeys::take();
    let mut game = Game::new(&mut random);
    let mut held = [false; 3];
    loop {
        let start = uptime_ms();
        let (mut tapped, mut fires) = ([false; 3], false);
        for event in keys.events() {
            let key = match event.place {
                place::ESCAPE => return Ok(()),
                place::LEFT | place::A => 0,
                place::RIGHT | place::D => 1,
                place::UP | place::W => 2,
                place::SPACE => {
                    fires |= event.is_down;
                    continue;
                }
                place::R if event.is_down && game.lives == 0 => {
                    let next_shot = game.next_shot;
                    game = Game { next_shot, ..Game::new(&mut random) };
                    continue;
                }
                _ => continue,
            };
            held[key] = event.is_down;
            tapped[key] |= event.is_down;
        }
        let [left, right, burns] = [0, 1, 2].map(|key| held[key] || tapped[key]);
        if game.lives > 0 {
            game.step([left, right], burns, fires, start, &mut random);
        }
        game.draw(&mut canvas.surface(), burns);
        canvas.show();
        sleep_until_frame_ends(start, FRAME_MS);
    }
}

ulib::main!(run);
