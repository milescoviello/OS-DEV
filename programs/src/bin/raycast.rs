#![no_std]
#![no_main]

use draw::{Rect, Surface};
use programs::trig::{cos, sin};
use ulib::keys::{RawKeys, place};
use ulib::sound::beep;
use ulib::time::sleep_until_frame_ends;
use ulib::{Canvas, Random, canvas, uptime_ms};

const WIDTH: usize = 320;
const HEIGHT: i32 = 200;
const MAP: [&[u8; 16]; 16] = [
    b"################",
    b"#..............#",
    b"#..##..####..#.#",
    b"#..#......#..#.#",
    b"#..#..##..#....#",
    b"#.....#.....##.#",
    b"#..####..#..#..#",
    b"#........#.....#",
    b"#..##..###..##.#",
    b"#...#.......#..#",
    b"#.#.#.####..#..#",
    b"#.#........#...#",
    b"#.####..##....G#",
    b"#..........#...#",
    b"#..##..##..#...#",
    b"################",
];
const ENEMIES: [[f32; 2]; 6] = [[7.5, 7.5], [12.5, 2.5], [2.5, 13.5], [13.5, 5.5], [5.5, 9.5], [9.5, 11.5]];
const WALK: f32 = 0.08;
const TURN: f32 = 0.05;
const NEAR: f32 = 0.1;
const SHOT_MS: u64 = 250;
const FRAME_MS: u64 = 16;

const SKY: u32 = 0x223344;
const FLOOR: u32 = 0x3A2F25;
const GOAL: u32 = 0x22FF44;
const WALLS: [u32; 2] = [0x4060C0, 0xB04030];
const ENEMY: u32 = 0xFF4422;
const SIGHT: u32 = 0xFFFFFF;

fn tile(x: i32, y: i32) -> u8 {
    let row = usize::try_from(y).ok().and_then(|y| MAP.get(y));
    row.and_then(|row| row.get(usize::try_from(x).ok()?)).copied().unwrap_or(b'#')
}

fn is_wall([x, y]: [f32; 2]) -> bool {
    matches!(tile(x as i32, y as i32), b'#' | b'G')
}

fn shaded(color: u32, distance: f32, is_dark: bool) -> u32 {
    let light = ((255.0 / (1.0 + distance * distance * 0.06)) as i32).clamp(24, 255) as u32;
    let light = if is_dark { light * 3 / 4 } else { light };
    u32::from_be_bytes(color.to_be_bytes().map(|byte| (u32::from(byte) * light / 256) as u8))
}

struct Hit {
    distance: f32,
    color: u32,
}

struct World {
    you: [f32; 2],
    direction: [f32; 2],
    plane: [f32; 2],
    enemies: [Option<[f32; 2]>; ENEMIES.len()],
    distances: [f32; WIDTH],
    touches_goal: bool,
    has_won: bool,
    next_shot: u64,
}

#[derive(Default)]
struct Moves {
    forward: bool,
    back: bool,
    left: bool,
    right: bool,
}

impl World {
    fn walk(&mut self, step: f32) {
        let [x, y] = [0, 1].map(|axis| self.you[axis] + self.direction[axis] * step);
        for next in [[x, self.you[1]], [self.you[0], y]] {
            self.touches_goal |= tile(next[0] as i32, next[1] as i32) == b'G';
        }
        if !is_wall([x, self.you[1]]) {
            self.you[0] = x;
        }
        if !is_wall([self.you[0], y]) {
            self.you[1] = y;
        }
    }

    fn turn(&mut self, angle: f32) {
        let (cosine, sine) = (cos(angle), sin(angle));
        let turned = |[x, y]: [f32; 2]| [x * cosine - y * sine, x * sine + y * cosine];
        (self.direction, self.plane) = (turned(self.direction), turned(self.plane));
    }

    fn move_enemies(&mut self, random: &mut Random) {
        const STEP: f32 = 0.02;
        for enemy in self.enemies.iter_mut().flatten() {
            let [x, y] = [self.you[0] - enemy[0], self.you[1] - enemy[1]];
            let square = x * x + y * y;
            if square < 0.25 {
                beep(150, 60);
                *enemy = [0; 2].map(|_| 1.5 + random.below(13) as f32);
                continue;
            }
            let part = 1.0 / if square < 0.0001 { 0.01 } else { x.abs() + y.abs() };
            let next = [enemy[0] + x * part * STEP, enemy[1] + y * part * STEP];
            if !is_wall([next[0], enemy[1]]) {
                enemy[0] = next[0];
            }
            if !is_wall([enemy[0], next[1]]) {
                enemy[1] = next[1];
            }
        }
    }

    fn step(&mut self, moves: &Moves, random: &mut Random) {
        if moves.forward {
            self.walk(WALK);
        }
        if moves.back {
            self.walk(-WALK);
        }
        if moves.left || moves.right {
            self.turn(if moves.left { TURN } else { -TURN });
        }
        self.move_enemies(random);
        if self.touches_goal {
            self.has_won = true;
            beep(880, 120);
            beep(1320, 180);
        }
    }

    fn look(&self, column: usize) -> Hit {
        let across = 2.0 * column as f32 / WIDTH as f32 - 1.0;
        let ray = [0, 1].map(|axis| self.direction[axis] + self.plane[axis] * across);
        let mut cell = self.you.map(|part| part as i32);
        let per_cell = ray.map(|part| if part == 0.0 { 1e30 } else { (1.0 / part).abs() });
        let mut next = [0, 1].map(|axis| {
            let (you, cell) = (self.you[axis], cell[axis] as f32);
            (if ray[axis] < 0.0 { you - cell } else { cell + 1.0 - you }) * per_cell[axis]
        });
        let mut axis = 0;
        for _ in 0..64 {
            axis = usize::from(next[0] >= next[1]);
            next[axis] += per_cell[axis];
            cell[axis] += if ray[axis] < 0.0 { -1 } else { 1 };
            if tile(cell[0], cell[1]) != b'.' {
                break;
            }
        }
        let distance = (next[axis] - per_cell[axis]).max(0.01);
        let is_goal = tile(cell[0], cell[1]) == b'G';
        let color = if is_goal { GOAL } else { WALLS[(cell[0] + cell[1]) as usize & 1] };
        Hit { distance, color: shaded(color, distance, axis == 1) }
    }

    fn seen(&self, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let [x, y] = [x - self.you[0], y - self.you[1]];
        let ([dx, dy], [px, py]) = (self.direction, self.plane);
        let part = 1.0 / (px * dy - dx * py);
        let place = [part * (dy * x - dx * y), part * (-py * x + px * y)];
        (place[1] > NEAR).then_some(place)
    }

    fn draw_walls(&mut self, surface: &mut Surface) {
        surface.fill(Rect::new(0, 0, WIDTH as i32, HEIGHT / 2), SKY);
        surface.fill(Rect::new(0, HEIGHT / 2, WIDTH as i32, HEIGHT / 2), FLOOR);
        for x in 0..WIDTH {
            let Hit { distance, color } = self.look(x);
            self.distances[x] = distance;
            let half = (HEIGHT as f32 / distance) as i32 / 2;
            surface.fill(Rect::new(x as i32, HEIGHT / 2 - half, 1, 2 * half), color);
        }
    }

    fn draw_enemies(&self, surface: &mut Surface) {
        let mut order: [usize; ENEMIES.len()] = core::array::from_fn(|index| index);
        let square = |index: usize| {
            let [x, y] = self.enemies[index].map_or([0.0; 2], |[x, y]| [self.you[0] - x, self.you[1] - y]);
            x * x + y * y
        };
        order.sort_by(|&a, &b| square(b).total_cmp(&square(a)));
        for [across, depth] in order.into_iter().filter_map(|index| self.seen(self.enemies[index]?)) {
            let middle = ((WIDTH / 2) as f32 * (1.0 + across / depth)) as i32;
            let radius = ((HEIGHT as f32 / depth) as i32).min(HEIGHT) / 2;
            if radius < 1 {
                continue;
            }
            let color = shaded(ENEMY, depth, false);
            for x in (middle - radius).max(0)..=(middle + radius).min(WIDTH as i32 - 1) {
                if depth >= self.distances[x as usize] {
                    continue;
                }
                let half = (0..=radius).rev().find(|y| (x - middle).pow(2) + y * y <= radius * radius).unwrap_or(0);
                surface.fill(Rect::new(x, HEIGHT / 2 - half, 1, 2 * half + 1), color);
            }
        }
    }

    fn shoot(&mut self) {
        beep(1500, 25);
        let mut nearest = None;
        for (index, enemy) in self.enemies.iter().enumerate() {
            let Some([across, depth]) = enemy.and_then(|enemy| self.seen(enemy)) else { continue };
            let is_hit = across.abs() <= 0.35 * depth && depth < self.distances[WIDTH / 2];
            if is_hit && nearest.is_none_or(|(_, least)| depth < least) {
                nearest = Some((index, depth));
            }
        }
        if let Some((index, _)) = nearest {
            self.enemies[index] = None;
            beep(700, 40);
            beep(400, 60);
        }
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut world = World {
        you: [2.5, 7.5],
        direction: [1.0, 0.0],
        plane: [0.0, 0.66],
        enemies: ENEMIES.map(Some),
        distances: [0.0; WIDTH],
        touches_goal: false,
        has_won: false,
        next_shot: 0,
    };
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    let keys = RawKeys::take();
    let mut held = Moves::default();
    loop {
        let start = uptime_ms();
        let (mut tapped, mut fires) = (Moves::default(), false);
        for event in keys.events() {
            let (held, tapped) = match event.place {
                place::ESCAPE => return Ok(()),
                place::UP | place::W => (&mut held.forward, &mut tapped.forward),
                place::DOWN | place::S => (&mut held.back, &mut tapped.back),
                place::LEFT | place::A => (&mut held.left, &mut tapped.left),
                place::RIGHT | place::D => (&mut held.right, &mut tapped.right),
                place::SPACE => {
                    fires |= event.is_down;
                    continue;
                }
                _ => continue,
            };
            *held = event.is_down;
            *tapped |= event.is_down;
        }
        let moves = Moves {
            forward: held.forward || tapped.forward,
            back: held.back || tapped.back,
            left: held.left || tapped.left,
            right: held.right || tapped.right,
        };
        if !world.has_won {
            world.step(&moves, &mut random);
        }
        let mut surface = canvas.surface();
        world.draw_walls(&mut surface);
        world.draw_enemies(&mut surface);
        surface.fill(Rect::new(WIDTH as i32 / 2 - 4, HEIGHT / 2, 9, 1), SIGHT);
        surface.fill(Rect::new(WIDTH as i32 / 2, HEIGHT / 2 - 4, 1, 9), SIGHT);
        if fires && !world.has_won && start >= world.next_shot {
            world.next_shot = start + SHOT_MS;
            world.shoot();
        }
        canvas.show();
        sleep_until_frame_ends(start, FRAME_MS);
    }
}

ulib::main!(run);
