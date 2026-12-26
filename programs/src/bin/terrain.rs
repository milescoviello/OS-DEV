#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use core::f32::consts::PI;

use programs::scenery::{Glow, draw_sky};
use programs::trig::{cos, sin, sqrt};
use programs::whole::whole;
use ulib::keys::{DOWN, ESCAPE, LEFT, RIGHT, UP, poll_key};
use ulib::{Canvas, canvas, console, sleep_ms};

const WIDTH: usize = 480;
const HEIGHT: usize = 360;
const ROOT_ROUNDS: u32 = 10;
const NEAREST: f32 = 0.25;
const FOCAL: f32 = 1.25 * (HEIGHT as f32 * 0.5);
const ROWS: usize = 60;
const COLUMNS: usize = 56;
const STEP: f32 = 1.6;
const FOG_STARTS: f32 = 28.0;
const FOG_ENDS: f32 = ROWS as f32 * STEP * 0.95;
const FOG: [i32; 3] = [0x9F, 0xB6, 0xCF];
const TREE_SPACING: f32 = 5.5;

type Vector = [f32; 3];

fn length([x, y, z]: Vector) -> f32 {
    sqrt(x * x + y * y + z * z, ROOT_ROUNDS)
}

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn between(from: Vector, to: Vector) -> Vector {
    [to[0] - from[0], to[1] - from[1], to[2] - from[2]]
}

fn ground_at(x: f32, z: f32) -> f32 {
    let waves = [
        sin(x * 0.045) * 7.0,
        cos(z * 0.039) * 7.0,
        sin(x * 0.11 + z * 0.09) * 3.0,
        cos(x * 0.21 - z * 0.17) * 1.6,
        sin(x * 0.5 + z * 0.43) * 0.5,
    ];
    waves.into_iter().fold(0.0, |height, wave| height + wave)
}

fn ground_color(height: f32) -> [i32; 3] {
    const DEEP: [i32; 3] = [18, 38, 92];
    const WATER: [i32; 3] = [28, 66, 150];
    const SAND: [i32; 3] = [200, 188, 128];
    const GRASS: [i32; 3] = [66, 140, 52];
    const MOSS: [i32; 3] = [92, 116, 58];
    const ROCK: [i32; 3] = [120, 112, 102];
    const SNOW: [i32; 3] = [238, 238, 250];
    let (from, to, part) = match height {
        ..-3.0 => (DEEP, WATER, (height + 9.0) / 6.0),
        ..0.0 => (WATER, SAND, (height + 3.0) / 3.0),
        ..1.5 => (SAND, GRASS, height / 1.5),
        ..6.0 => (GRASS, MOSS, (height - 1.5) / 4.5),
        ..10.0 => (MOSS, ROCK, (height - 6.0) / 4.0),
        _ => (ROCK, SNOW, (height - 10.0) / 4.0),
    };
    let part = part.clamp(0.0, 1.0);
    core::array::from_fn(|index| (from[index] as f32 + (to[index] - from[index]) as f32 * part) as i32)
}

fn fog_at(depth: f32) -> f32 {
    ((depth - FOG_STARTS) / (FOG_ENDS - FOG_STARTS)).clamp(0.0, 1.0)
}

fn mean_depth(sum: f32, part: f32) -> f32 {
    let per_depth = sum * part;
    if per_depth > 1e-5 { 1.0 / per_depth } else { 1e5 }
}

fn pixel(color: [i32; 3]) -> u32 {
    let [red, green, blue] = color.map(|part| part.min(255) as u32);
    red << 16 | green << 8 | blue
}

#[derive(Clone, Copy)]
struct Corner {
    x: f32,
    y: f32,
    per_depth: f32,
}

impl Corner {
    fn towards(&self, other: &Self, y: f32) -> (f32, f32) {
        let part = if other.y == self.y { 0.0 } else { (y - self.y) / (other.y - self.y) };
        (self.x + (other.x - self.x) * part, self.per_depth + (other.per_depth - self.per_depth) * part)
    }
}

struct Camera {
    eye: Vector,
    yaw: [f32; 2],
    pitch: [f32; 2],
}

impl Camera {
    fn project(&self, place: Vector) -> Option<Corner> {
        let [x, y, z] = between(self.eye, place);
        let ([yaw_sine, yaw_cosine], [pitch_sine, pitch_cosine]) = (self.yaw, self.pitch);
        let across = x * yaw_cosine - z * yaw_sine;
        let ahead = x * yaw_sine + z * yaw_cosine;
        let up = y * pitch_cosine - ahead * pitch_sine;
        let depth = y * pitch_sine + ahead * pitch_cosine;
        (depth >= NEAREST).then(|| {
            let per_depth = 1.0 / depth;
            Corner {
                x: WIDTH as f32 * 0.5 + across * FOCAL * per_depth,
                y: HEIGHT as f32 * 0.5 - up * FOCAL * per_depth,
                per_depth,
            }
        })
    }
}

struct Screen {
    canvas: Canvas,
    depths: Vec<f32>,
}

impl Screen {
    fn triangle(&mut self, [mut a, mut b, mut c]: [Corner; 3], color: u32) {
        if b.y < a.y {
            (a, b) = (b, a);
        }
        if c.y < a.y {
            (a, c) = (c, a);
        }
        if c.y < b.y {
            (b, c) = (c, b);
        }
        let [top, bottom] = [a.y, c.y].map(|y| whole(y + 0.5));
        for y in top.max(0)..bottom.min(HEIGHT as i32) {
            let middle = y as f32 + 0.5;
            let mut left = a.towards(&c, middle);
            let mut right = if middle < b.y { a.towards(&b, middle) } else { b.towards(&c, middle) };
            if right.0 < left.0 {
                (left, right) = (right, left);
            }
            let start = whole(left.0 + 0.5).max(0) as usize;
            let end = whole(right.0 + 0.5).clamp(0, WIDTH as i32) as usize;
            if start >= end {
                continue;
            }
            let span = (right.0 - left.0).max(0.001);
            let row = y as usize * WIDTH;
            let pixels = &mut self.canvas.pixels_mut()[row..][start..end];
            let depths = &mut self.depths[row..][start..end];
            for (index, (pixel, depth)) in pixels.iter_mut().zip(depths).enumerate() {
                let x = (start + index) as i32 as f32;
                let per_depth = left.1 + (right.1 - left.1) * ((x + 0.5 - left.0) / span);
                if per_depth > *depth {
                    *depth = per_depth;
                    *pixel = color;
                }
            }
        }
    }
}

struct Flight {
    screen: Screen,
    light: Vector,
    place: Vector,
    yaw: f32,
    pitch: f32,
    speed: f32,
    is_flying: bool,
}

impl Flight {
    fn new(canvas: Canvas) -> Self {
        const LIGHT: Vector = [0.5, 0.75, -0.35];
        let mut depths = Vec::new();
        depths.resize(WIDTH * HEIGHT, 0.0);
        let size = length(LIGHT);
        Self {
            screen: Screen { canvas, depths },
            light: LIGHT.map(|part| part / size),
            place: [0.0; 3],
            yaw: 0.0,
            pitch: -0.32,
            speed: 0.55,
            is_flying: true,
        }
    }

    fn act_on(&mut self, key: u8) {
        match key.to_ascii_lowercase() {
            b'+' | b'=' => self.speed = (self.speed + 0.15).min(2.5),
            b'-' | b'_' => self.speed = (self.speed - 0.15).max(0.0),
            b'a' | LEFT => self.yaw -= 0.05,
            b'd' | RIGHT => self.yaw += 0.05,
            b'w' | UP => self.pitch = (self.pitch - 0.04).max(-0.9),
            b's' | DOWN => self.pitch = (self.pitch + 0.04).min(0.4),
            b' ' => self.is_flying = !self.is_flying,
            _ => {}
        }
    }

    fn fly(&mut self) -> Camera {
        const HEIGHT: f32 = 9.0;
        let (yaw, pitch) = ([sin(self.yaw), cos(self.yaw)], [sin(self.pitch), cos(self.pitch)]);
        if self.is_flying {
            self.place[0] += yaw[0] * self.speed;
            self.place[2] += yaw[1] * self.speed;
        }
        let wanted = ground_at(self.place[0], self.place[2]) + HEIGHT;
        self.place[1] += (wanted - self.place[1]) * 0.12;
        Camera { eye: self.place, yaw, pitch }
    }

    fn draw_ground(&mut self, camera: &Camera) {
        const STRIDE: usize = COLUMNS + 1;
        let [sine, cosine] = camera.yaw;
        let points: Vec<(Vector, Option<Corner>)> = (0..(ROWS + 1) * STRIDE)
            .map(|index| {
                let ahead = (index / STRIDE) as f32 * STEP;
                let across = (index % STRIDE) as f32 - (COLUMNS / 2) as f32;
                let across = across * STEP;
                let x = camera.eye[0] + sine * ahead + cosine * across;
                let z = camera.eye[2] + cosine * ahead + -sine * across;
                let place = [x, ground_at(x, z), z];
                (place, camera.project(place))
            })
            .collect();
        for index in (0..ROWS * STRIDE).filter(|index| index % STRIDE < COLUMNS) {
            let [near, right, far, far_right] =
                [index, index + 1, index + STRIDE, index + STRIDE + 1].map(|index| points[index]);
            let (Some(a), Some(b), Some(c), Some(d)) = (near.1, right.1, far.1, far_right.1) else { continue };
            let normal = cross(between(near.0, far.0), between(near.0, right.0));
            let shade = (dot(normal, self.light) / length(normal).max(1e-4)).max(0.0);
            let light = 0.32 + 0.78 * shade;
            let fog = fog_at(mean_depth(a.per_depth + b.per_depth + c.per_depth + d.per_depth, 0.25));
            let color = |heights: [Vector; 3]| {
                let height = (heights[0][1] + heights[1][1] + heights[2][1]) * 0.3333;
                let base = ground_color(height);
                pixel(core::array::from_fn(|index| {
                    let lit = (base[index] as f32 * light) as i32;
                    (lit as f32 + (FOG[index] - lit) as f32 * fog) as i32
                }))
            };
            self.screen.triangle([a, b, c], color([near.0, right.0, far.0]));
            self.screen.triangle([b, d, c], color([right.0, far_right.0, far.0]));
        }
    }

    fn draw_leaf(&mut self, camera: &Camera, corners: [Vector; 3], base: [i32; 3]) {
        let [Some(a), Some(b), Some(c)] = corners.map(|corner| camera.project(corner)) else { return };
        let normal = cross(between(corners[0], corners[1]), between(corners[0], corners[2]));
        let shade = (dot(normal, self.light) / length(normal).max(1e-4)).abs();
        let light = 0.38 + 0.66 * shade;
        let fog = fog_at(mean_depth(a.per_depth + b.per_depth + c.per_depth, 0.3333));
        let color = core::array::from_fn(|index| {
            let lit = (base[index] as f32 * light) as i32;
            lit + ((FOG[index] - lit) as f32 * fog) as i32
        });
        self.screen.triangle([a, b, c], pixel(color));
    }

    fn draw_tree(&mut self, camera: &Camera, [x, ground, z]: Vector, hash: u32) {
        const HALF_TRUNK: f32 = 0.17;
        const CROWN: f32 = 1.05;
        const TRUNK: [i32; 3] = [0x6B, 0x4A, 0x2A];
        let top = ground + 1.0;
        let tip = [x, top + (2.3 + (hash >> 12 & 7) as f32 * 0.18), z];
        let leaf = if hash >> 16 & 1 != 0 { [0x2F, 0x7D, 0x34] } else { [0x35, 0x7F, 0x3C] };
        let (left, right, front, back) = (x - HALF_TRUNK, x + HALF_TRUNK, z - HALF_TRUNK, z + HALF_TRUNK);
        let corners = [[left, front], [right, front], [right, back], [left, back]];
        for index in 0..corners.len() {
            let ([x, z], [next_x, next_z]) = (corners[index], corners[(index + 1) % corners.len()]);
            let far_corner = [next_x, top, next_z];
            self.draw_leaf(camera, [[x, ground, z], [next_x, ground, next_z], far_corner], TRUNK);
            self.draw_leaf(camera, [[x, ground, z], far_corner, [x, top, z]], TRUNK);
        }
        for side in 0..6u8 {
            let corner = |side: u8| {
                let angle = 2.0 * PI * f32::from(side) / 6.0;
                [x + CROWN * cos(angle), top, z + CROWN * sin(angle)]
            };
            self.draw_leaf(camera, [corner(side), corner(side + 1), tip], leaf);
        }
    }

    fn draw_trees(&mut self, camera: &Camera) {
        const FAR: i32 = (ROWS as f32 * STEP * 0.8 / TREE_SPACING) as i32;
        const BEHIND: f32 = -3.0;
        let [middle_x, middle_z] = [camera.eye[0], camera.eye[2]].map(|part| (part / TREE_SPACING) as i32);
        for (row, column) in (-FAR..=FAR).flat_map(|row| (-FAR..=FAR).map(move |column| (row, column))) {
            let (x, z) = (middle_x + column, middle_z + row);
            let hash = (x.wrapping_mul(73_856_093) ^ z.wrapping_mul(19_349_663)).cast_unsigned();
            let hash = (hash ^ hash >> 13).wrapping_mul(0x5BD1_E995);
            let hash = hash ^ hash >> 15;
            if hash & 3 != 0 {
                continue;
            }
            let moved = |cell: i32, shift: u32| {
                let shift = ((hash >> shift & 15) as f32 / 15.0 - 0.5) * TREE_SPACING * 0.7;
                (cell as f32 + 0.5) * TREE_SPACING + shift
            };
            let (x, z) = (moved(x, 4), moved(z, 8));
            let ahead = (x - camera.eye[0]) * camera.yaw[0] + (z - camera.eye[2]) * camera.yaw[1];
            if ahead < BEHIND {
                continue;
            }
            let ground = ground_at(x, z);
            if (0.4..=7.0).contains(&ground) {
                self.draw_tree(camera, [x, ground, z], hash);
            }
        }
    }

    fn draw(&mut self) {
        const SUN: Glow =
            Glow { place: [WIDTH as i32 * 3 / 5, HEIGHT as i32 / 3], square: 9000, strength: 170, blue: 6 };
        let camera = self.fly();
        self.screen.depths.fill(0.0);
        draw_sky(self.screen.canvas.pixels_mut(), WIDTH, [[30, 120], [60, 120], [110, 70]], &SUN, |_, _| None);
        self.draw_ground(&camera);
        self.draw_trees(&camera);
        self.screen.canvas.show();
    }
}

fn run() -> Result<(), canvas::Error> {
    let canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    console::show_caret(false);
    let mut flight = Flight::new(canvas);
    loop {
        match poll_key() {
            Some(b'q' | b'Q' | ESCAPE) => return Ok(()),
            Some(key) => flight.act_on(key),
            None => {}
        }
        flight.draw();
        sleep_ms(16);
    }
}

ulib::main!(run);
