#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use core::f32::consts::PI;

use programs::scenery::{Glow, draw_sky};
use programs::trig::{cos, sin, sqrt};
use programs::whole::whole;
use ulib::keys::{self, ESCAPE, poll_key};
use ulib::{Canvas, canvas, console, sleep_ms};

const WIDTH: usize = 480;
const HEIGHT: usize = 360;
const TEXTURE: usize = 256;
const ROOT_ROUNDS: u32 = 12;
const NEAREST: f32 = 0.12;
const FOCAL: f32 = 1.3 * (HEIGHT as f32 * 0.5);
const FLOOR: f32 = -1.25;
const SHADOW: f32 = -1.249;
const PITCH: f32 = 0.45;
const YAW: f32 = 0.5;
const UP: [f32; 3] = [0.0, 1.0, 0.0];
const WHITE: [i32; 3] = [256; 3];

type Vector = [f32; 3];
type Texture = Vec<u32>;

fn length([x, y, z]: Vector) -> f32 {
    sqrt(x * x + y * y + z * z, ROOT_ROUNDS)
}

fn unit(vector: Vector) -> Vector {
    let length = length(vector);
    vector.map(|part| part / length)
}

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn rgb([red, green, blue]: [i32; 3]) -> u32 {
    (red as u32) << 16 | (green as u32) << 8 | blue as u32
}

#[derive(Clone, Copy)]
struct Point {
    place: Vector,
    normal: Vector,
    texture: [f32; 2],
}

#[derive(Default)]
struct Mesh {
    points: Vec<Point>,
    triangles: Vec<[usize; 3]>,
}

impl Mesh {
    fn add(&mut self, place: Vector, normal: Vector, texture: [f32; 2]) {
        self.points.push(Point { place, normal, texture });
    }

    fn connect(&mut self, rows: usize, columns: usize) {
        let stride = columns + 1;
        for (row, column) in (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column))) {
            let first = row * stride + column;
            let below = first + stride;
            self.triangles.extend([[first, below, first + 1], [first + 1, below, below + 1]]);
        }
    }

    fn sphere() -> Self {
        const ROWS: usize = 22;
        const COLUMNS: usize = 34;
        let mut mesh = Self::default();
        for row in 0..=ROWS {
            let down = PI * row as f32 / ROWS as f32;
            let (sine, cosine) = (sin(down), cos(down));
            for column in 0..=COLUMNS {
                let around = 2.0 * PI * column as f32 / COLUMNS as f32;
                let place = [sine * cos(around), cosine, sine * sin(around)];
                mesh.add(place, place, [column as f32 / COLUMNS as f32 * 4.0, row as f32 / ROWS as f32 * 2.0]);
            }
        }
        mesh.connect(ROWS, COLUMNS);
        mesh
    }

    fn torus() -> Self {
        const ROWS: usize = 40;
        const COLUMNS: usize = 20;
        const LARGE: f32 = 0.72;
        const SMALL: f32 = 0.32;
        let mut mesh = Self::default();
        for row in 0..=ROWS {
            let around = 2.0 * PI * row as f32 / ROWS as f32;
            let (cosine, sine) = (cos(around), sin(around));
            for column in 0..=COLUMNS {
                let angle = 2.0 * PI * column as f32 / COLUMNS as f32;
                let (out, up) = (cos(angle), sin(angle));
                let place = [(LARGE + SMALL * out) * cosine, SMALL * up, (LARGE + SMALL * out) * sine];
                let texture = [row as f32 / ROWS as f32 * 6.0, column as f32 / COLUMNS as f32 * 1.0];
                mesh.add(place, [out * cosine, up, out * sine], texture);
            }
        }
        mesh.connect(ROWS, COLUMNS);
        mesh
    }

    fn cube() -> Self {
        const SIDES: [(Vector, [Vector; 4]); 6] = [
            ([0.0, 0.0, 1.0], [[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]]),
            ([0.0, 0.0, -1.0], [[1.0, -1.0, -1.0], [-1.0, -1.0, -1.0], [-1.0, 1.0, -1.0], [1.0, 1.0, -1.0]]),
            ([1.0, 0.0, 0.0], [[1.0, -1.0, 1.0], [1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0]]),
            ([-1.0, 0.0, 0.0], [[-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [-1.0, 1.0, 1.0], [-1.0, 1.0, -1.0]]),
            ([0.0, 1.0, 0.0], [[-1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, -1.0], [-1.0, 1.0, -1.0]]),
            ([0.0, -1.0, 0.0], [[-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [-1.0, -1.0, 1.0]]),
        ];
        const TEXTURE: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut mesh = Self::default();
        for (normal, corners) in SIDES {
            let first = mesh.points.len();
            corners
                .into_iter()
                .zip(TEXTURE)
                .for_each(|(place, texture)| mesh.add(place.map(|part| part * 0.8), normal, texture));
            mesh.triangles.extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
        }
        mesh
    }

    /// The tube's direction is carried along the curve, because a fresh one at every point would twist it.
    fn knot() -> Self {
        const ROWS: usize = 140;
        const COLUMNS: usize = 14;
        const TUBE: f32 = 0.42;
        const SCALE: f32 = 0.34;
        const AHEAD: f32 = 0.012;
        let curve = |t: f32| [(2.0 + cos(3.0 * t)) * cos(2.0 * t), (2.0 + cos(3.0 * t)) * sin(2.0 * t), sin(3.0 * t)];
        let across = |[x, y, z]: Vector, along: Vector| {
            let part = dot([x, y, z], along);
            [x - part * along[0], y - part * along[1], z - part * along[2]]
        };
        let mut mesh = Self::default();
        let mut normal = UP;
        for row in 0..=ROWS {
            let t = 2.0 * PI * row as f32 / ROWS as f32;
            let (middle, next) = (curve(t), curve(t + AHEAD));
            let along: Vector = core::array::from_fn(|axis| next[axis] - middle[axis]);
            let size = length(along).max(1e-5);
            let along = along.map(|part| part / size);
            normal = across(normal, along);
            if length(normal) < 1e-4 {
                normal = across([1.0, 0.0, 0.0], along);
            }
            normal = unit(normal);
            let [nx, ny, nz] = normal;
            let [tx, ty, tz] = along;
            let side = [ty * nz - tz * ny, tz * nx - tx * nz, tx * ny - ty * nx];
            for column in 0..=COLUMNS {
                let angle = 2.0 * PI * column as f32 / COLUMNS as f32;
                let (cosine, sine) = (cos(angle), sin(angle));
                let out: Vector = core::array::from_fn(|axis| normal[axis] * cosine + side[axis] * sine);
                let place = core::array::from_fn(|axis| (middle[axis] + TUBE * out[axis]) * SCALE);
                mesh.add(place, out, [row as f32 / ROWS as f32 * 9.0, column as f32 / COLUMNS as f32 * 1.0]);
            }
        }
        mesh.connect(ROWS, COLUMNS);
        mesh
    }
}

const MODELS: [fn() -> Mesh; 4] = [Mesh::sphere, Mesh::torus, Mesh::cube, Mesh::knot];
const MODEL_COLORS: [[[i32; 3]; 3]; 4] = [
    [[45, 110, 200], [70, 150, 240], [150, 240, 255]],
    [[150, 95, 20], [220, 150, 40], [255, 225, 130]],
    [[60, 60, 200], [200, 60, 60], [240, 240, 240]],
    [[30, 150, 140], [40, 210, 185], [120, 255, 230]],
];

fn make_texture(color: impl Fn(usize, usize) -> u32) -> Texture {
    (0..TEXTURE * TEXTURE).map(|index| color(index % TEXTURE, index / TEXTURE)).collect()
}

fn model_texture([dark, light, grid]: [[i32; 3]; 3]) -> Texture {
    make_texture(|x, y| {
        let is_light = (x / 32 + y / 32) & 1 != 0;
        let is_grid = x % 32 < 2 || y % 32 < 2;
        rgb(if is_grid {
            grid
        } else if is_light {
            light
        } else {
            dark
        })
    })
}

fn floor_texture() -> Texture {
    make_texture(|x, y| {
        let is_light = (x / 128 + y / 128) & 1 != 0;
        let is_grid = x % 128 < 3 || y % 128 < 3;
        let grey = if is_grid {
            200
        } else if is_light {
            150
        } else {
            60
        };
        rgb([grey, grey, grey + 20])
    })
}

/// The values change evenly over a triangle on the screen only when they are divided by the depth.
#[derive(Clone, Copy)]
struct Corner {
    x: f32,
    y: f32,
    per_depth: f32,
    values: [f32; 3],
}

impl Corner {
    fn towards(&self, other: &Self, y: f32) -> Self {
        let part = if other.y == self.y { 0.0 } else { (y - self.y) / (other.y - self.y) };
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self {
            x: mix(self.x, other.x),
            y,
            per_depth: mix(self.per_depth, other.per_depth),
            values: core::array::from_fn(|index| mix(self.values[index], other.values[index])),
        }
    }
}

fn faces_viewer([a, b, c]: [Corner; 3]) -> bool {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) > 0.0
}

#[derive(Clone, Copy)]
struct Turn {
    sine: f32,
    cosine: f32,
}

impl Turn {
    fn new(angle: f32) -> Self {
        Self { sine: sin(angle), cosine: cos(angle) }
    }

    fn apply(self, a: f32, b: f32) -> (f32, f32) {
        (a * self.cosine - b * self.sine, a * self.sine + b * self.cosine)
    }
}

struct Camera {
    yaw: Turn,
    pitch: Turn,
    distance: f32,
    lights: [Vector; 2],
}

impl Camera {
    fn project(&self, point: &Point) -> Corner {
        let turned = |[x, y, z]: Vector| {
            let (x, z) = self.yaw.apply(x, z);
            let (y, z) = self.pitch.apply(y, z);
            [x, y, z]
        };
        let [x, y, z] = turned(point.place);
        let depth = (z + self.distance).max(NEAREST);
        let normal = turned(point.normal);
        let [main, second] = self.lights.map(|light| {
            let light = dot(normal, light);
            if light < 0.0 { 0.0 } else { light }
        });
        let shine = [(); 3].iter().fold(main, |power, ()| power * power) * 0.4;
        let light = 0.22 + 0.78 * main + 0.18 * second + shine;
        let per_depth = 1.0 / depth;
        Corner {
            x: WIDTH as f32 * 0.5 + (x * FOCAL) * per_depth,
            y: HEIGHT as f32 * 0.5 - (y * FOCAL) * per_depth,
            per_depth,
            values: [point.texture[0] * per_depth, point.texture[1] * per_depth, light * per_depth],
        }
    }
}

enum Paint<'a> {
    Shadow,
    Flat(u32),
    Textured(&'a Texture),
}

struct Screen {
    canvas: Canvas,
    depths: Vec<f32>,
}

impl Screen {
    fn triangle(&mut self, [mut a, mut b, mut c]: [Corner; 3], paint: &Paint, tint: [i32; 3]) {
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
            if right.x < left.x {
                (left, right) = (right, left);
            }
            let start = whole(left.x + 0.5).max(0) as usize;
            let end = whole(right.x + 0.5).clamp(0, WIDTH as i32) as usize;
            if start < end {
                self.line(y as usize * WIDTH, start..end, &left, &right, paint, tint);
            }
        }
    }

    fn line(
        &mut self,
        row: usize,
        columns: core::ops::Range<usize>,
        left: &Corner,
        right: &Corner,
        paint: &Paint,
        tint: [i32; 3],
    ) {
        let pixels = &mut self.canvas.pixels_mut()[row..][columns.clone()];
        let depths = &mut self.depths[row..][columns.clone()];
        if let Paint::Shadow = paint {
            for (pixel, _) in pixels.iter_mut().zip(depths).filter(|(_, depth)| **depth > 1e-4) {
                *pixel = *pixel >> 1 & 0x7F_7F7F;
            }
            return;
        }
        match paint {
            Paint::Textured(texture) => {
                let texture: &[u32; TEXTURE * TEXTURE] = texture.first_chunk().expect("a whole texture");
                fill(columns.start as i32, pixels, depths, [left, right], tint, |across, down| {
                    let [x, y] = [across, down].map(|part| whole(part * TEXTURE as f32) as usize % TEXTURE);
                    texture[y * TEXTURE + x]
                });
            }
            Paint::Flat(color) => fill(columns.start as i32, pixels, depths, [left, right], tint, |_, _| *color),
            Paint::Shadow => {}
        }
    }
}

fn fill(
    start: i32,
    pixels: &mut [u32],
    depths: &mut [f32],
    [left, right]: [&Corner; 2],
    tint: [i32; 3],
    color_at: impl Fn(f32, f32) -> u32,
) {
    let all = |corner: &Corner| [corner.per_depth, corner.values[0], corner.values[1], corner.values[2]];
    let (from, to) = (all(left), all(right));
    let change: [f32; 4] = core::array::from_fn(|index| to[index] - from[index]);
    let (edge, span) = (left.x, (right.x - left.x).max(0.001));
    for (index, (pixel, depth)) in pixels.iter_mut().zip(depths).enumerate() {
        let part = ((start + index as i32) as f32 + 0.5 - edge) / span;
        let [per_depth, across, down, light]: [f32; 4] =
            core::array::from_fn(|index| from[index] + change[index] * part);
        if per_depth <= *depth {
            continue;
        }
        *depth = per_depth;
        let real_depth = 1.0 / per_depth;
        let color = color_at(across * real_depth, down * real_depth);
        let light = light * real_depth;
        let part = |shift: u32, tint: i32| ((whole((color >> shift & 255) as i32 as f32 * light) * tint) >> 8).min(255);
        *pixel = rgb([part(16, tint[0]), part(8, tint[1]), part(0, tint[2])]);
    }
}

struct Satellite {
    radius: f32,
    speed: f32,
    start: f32,
    tilt: f32,
    height: f32,
    scale: f32,
    tint: [i32; 3],
}

const SATELLITES: [Satellite; 4] = [
    Satellite { radius: 1.95, speed: 1.7, start: 0.0, tilt: 0.10, height: 0.45, scale: 0.32, tint: WHITE },
    Satellite { radius: 2.70, speed: 1.1, start: 2.1, tilt: 0.45, height: -0.10, scale: 0.22, tint: [256, 150, 110] },
    Satellite { radius: 1.45, speed: 2.6, start: 4.0, tilt: -0.35, height: 0.80, scale: 0.18, tint: [120, 180, 256] },
    Satellite { radius: 3.20, speed: 0.8, start: 1.0, tilt: 0.22, height: 0.10, scale: 0.28, tint: [150, 256, 160] },
];

struct Scene {
    screen: Screen,
    model: usize,
    mesh: Mesh,
    texture: Texture,
    floor: Texture,
    moon: Mesh,
    is_textured: bool,
    has_floor: bool,
    spins: bool,
    spin: f32,
    distance: f32,
    yaw: f32,
    pitch: f32,
    lights: [Vector; 2],
}

impl Scene {
    fn new(canvas: Canvas) -> Self {
        let mut depths = Vec::new();
        depths.resize(WIDTH * HEIGHT, 0.0);
        Self {
            screen: Screen { canvas, depths },
            model: 0,
            mesh: MODELS[0](),
            texture: model_texture(MODEL_COLORS[0]),
            floor: floor_texture(),
            moon: Mesh::sphere(),
            is_textured: true,
            has_floor: true,
            spins: true,
            spin: 0.0,
            distance: 4.2,
            yaw: YAW,
            pitch: PITCH,
            lights: [unit([0.4, 0.7, 0.6]), unit([-0.5, 0.2, -0.5])],
        }
    }

    fn act_on(&mut self, key: u8) {
        match key {
            b' ' => {
                self.model = (self.model + 1) % MODELS.len();
                self.mesh = MODELS[self.model]();
                self.texture = model_texture(MODEL_COLORS[self.model]);
            }
            b'+' | b'=' => self.distance = (self.distance - 0.3).max(2.2),
            b'-' | b'_' => self.distance = (self.distance + 0.3).min(9.0),
            keys::LEFT => self.yaw -= 0.12,
            keys::RIGHT => self.yaw += 0.12,
            keys::UP => self.pitch = (self.pitch + 0.1).min(1.45),
            keys::DOWN => self.pitch = (self.pitch - 0.1).max(0.05),
            b'r' | b'R' => self.spins = !self.spins,
            b't' | b'T' => self.is_textured = !self.is_textured,
            b'f' | b'F' => self.has_floor = !self.has_floor,
            _ => {}
        }
    }

    fn camera(&self, turn: f32) -> Camera {
        Camera { yaw: Turn::new(turn), pitch: Turn::new(-self.pitch), distance: self.distance, lights: self.lights }
    }

    fn draw_floor(&mut self, camera: &Camera) {
        const TILES: usize = 18;
        const EDGE: f32 = 9.0;
        const NOT_IN_FRONT: f32 = 2.0;
        let size = 2.0 * EDGE / TILES as f32;
        let paint = Paint::Textured(&self.floor);
        for (row, column) in (0..TILES).flat_map(|row| (0..TILES).map(move |column| (row, column))) {
            let [x, z] = [column, row].map(|place| -EDGE + place as f32 * size);
            let corner = |across: usize, down: usize| {
                let place = [if across == 0 { x } else { x + size }, FLOOR, if down == 0 { z } else { z + size }];
                camera.project(&Point { place, normal: UP, texture: [(column + across) as f32, (row + down) as f32] })
            };
            let corners = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
            if corners.iter().all(|corner| corner.per_depth <= NOT_IN_FRONT) {
                let [a, b, c, d] = corners;
                self.screen.triangle([a, c, b], &paint, WHITE);
                self.screen.triangle([a, d, c], &paint, WHITE);
            }
        }
    }

    fn draw_shadow(&mut self, camera: &Camera) {
        let turn = Turn::new(self.spin);
        let [light, _] = self.lights;
        for triangle in &self.mesh.triangles {
            let corners = triangle.map(|index| {
                let [x, y, z] = self.mesh.points[index].place;
                let (x, z) = turn.apply(x, z);
                let way = (y - SHADOW) / light[1];
                let place = [x - way * light[0], SHADOW, z - way * light[2]];
                camera.project(&Point { place, normal: UP, texture: [0.0; 2] })
            });
            self.screen.triangle(corners, &Paint::Shadow, WHITE);
        }
    }

    fn draw_satellites(&mut self, camera: &Camera) {
        const NOT_IN_FRONT: f32 = 4.0;
        let paint =
            if self.is_textured { Paint::Textured(&self.texture) } else { Paint::Flat(middle_of(&self.texture)) };
        for satellite in &SATELLITES {
            let angle = self.spin * satellite.speed + satellite.start;
            let tilt = Turn::new(satellite.tilt);
            let (x, away) = (satellite.radius * cos(angle), satellite.radius * sin(angle));
            let middle = [x, satellite.height - tilt.sine * away, tilt.cosine * away];
            let own = Turn::new(self.spin * (satellite.speed + 1.3));
            let corners: Vec<Corner> = self
                .moon
                .points
                .iter()
                .map(|point| {
                    let [x, y, z] = point.place.map(|part| part * satellite.scale);
                    let place = [
                        middle[0] + x * own.cosine - z * own.sine,
                        middle[1] + y,
                        middle[2] + x * own.sine + z * own.cosine,
                    ];
                    let [x, y, z] = point.normal;
                    let (x, z) = own.apply(x, z);
                    camera.project(&Point { place, normal: [x, y, z], ..*point })
                })
                .collect();
            for triangle in &self.moon.triangles {
                let triangle = triangle.map(|index| corners[index]);
                if faces_viewer(triangle) && triangle.iter().all(|corner| corner.per_depth <= NOT_IN_FRONT) {
                    self.screen.triangle(triangle, &paint, satellite.tint);
                }
            }
        }
    }

    fn draw_mesh(&mut self) {
        let camera = self.camera(self.yaw + self.spin);
        let paint =
            if self.is_textured { Paint::Textured(&self.texture) } else { Paint::Flat(middle_of(&self.texture)) };
        let corners: Vec<Corner> = self.mesh.points.iter().map(|point| camera.project(point)).collect();
        for triangle in &self.mesh.triangles {
            let triangle = triangle.map(|index| corners[index]);
            if faces_viewer(triangle) {
                self.screen.triangle(triangle, &paint, WHITE);
            }
        }
    }

    fn draw(&mut self) {
        const SUN: Glow =
            Glow { place: [WIDTH as i32 * 3 / 4, HEIGHT as i32 / 5], square: 11_000, strength: 200, blue: 5 };
        if self.spins {
            self.spin += 0.02;
        }
        self.screen.depths.fill(0.0);
        draw_sky(self.screen.canvas.pixels_mut(), WIDTH, [[10, 70], [14, 95], [46, 78]], &SUN, |x, y| {
            let hash = (x * 1973 + y * 9277) as u32;
            let hash = (hash ^ hash >> 13).wrapping_mul(0x5BD1_E995);
            let hash = hash ^ hash >> 15;
            (y < HEIGHT as i32 / 3 && hash & 1023 == 0).then_some(150 + (hash >> 10 & 63) as i32)
        });
        let camera = self.camera(self.yaw);
        if self.has_floor {
            self.draw_floor(&camera);
            self.draw_shadow(&camera);
        }
        self.draw_mesh();
        self.draw_satellites(&camera);
        self.screen.canvas.show();
    }
}

fn middle_of(texture: &Texture) -> u32 {
    texture[TEXTURE / 2 * TEXTURE + TEXTURE / 2]
}

fn run() -> Result<(), canvas::Error> {
    let canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    console::show_caret(false);
    let mut scene = Scene::new(canvas);
    loop {
        match poll_key() {
            Some(b'q' | b'Q' | ESCAPE) => return Ok(()),
            Some(key) => scene.act_on(key),
            None => {}
        }
        scene.draw();
        sleep_ms(16);
    }
}

ulib::main!(run);
