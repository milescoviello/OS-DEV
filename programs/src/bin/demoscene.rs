#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use programs::small_font::glyph;
use ulib::keys::{ESCAPE, poll_key};
use ulib::{Canvas, Random, canvas, console, sleep_ms, uptime_ms};

const WIDTH: i32 = 480;
const HEIGHT: i32 = 360;
const PIXELS: usize = (WIDTH * HEIGHT) as usize;
const EFFECT_MS: u64 = 11_000;
const FADE_MS: u64 = 700;
const MS_PER_TICK: u64 = 24;
const MESSAGE: &[u8] = b"OS-DEV DEMOSCENE   100 PERCENT SOFTWARE RENDERED   NO GPU   NO FLOATING POINT   \
    JUST FIXED-POINT MATH ON A RAW FRAMEBUFFER   PLASMA - TUNNEL - FIRE - 3D - \
    STARFIELD - METABALLS - JULIA   GREETINGS FROM A KERNEL BUILT ENTIRELY FROM \
    SCRATCH   PRESS SPACE FOR THE NEXT EFFECT   ENJOY THE SHOW    ";

static SINES: [i32; 1024] = {
    let mut sines = [0; 1024];
    let mut step = 0;
    while step < sines.len() {
        let degrees = step as i64 * 360 / 1024;
        let part = degrees % 180;
        let product = part * (180 - part);
        let sine = (4 * product * 4096 / (40_500 - product)) as i32;
        sines[step] = if degrees >= 180 { -sine } else { sine };
        step += 1;
    }
    sines
};

fn sine(angle: i32) -> i32 {
    SINES[(angle & 1023) as usize]
}

fn cosine(angle: i32) -> i32 {
    sine(angle.wrapping_add(256))
}

fn angle_of(x: i32, y: i32) -> i32 {
    let (width, height) = (x.abs(), y.abs());
    let part = match (width, height) {
        (0, 0) => return 0,
        _ if width >= height => height * 128 / width,
        _ => 256 - width * 128 / height,
    };
    match (x >= 0, y >= 0) {
        (true, true) => part,
        (false, true) => 512 - part,
        (false, false) => 512 + part,
        (true, false) => 1024 - part,
    }
}

fn root(value: i32) -> i32 {
    value.unsigned_abs().isqrt() as i32
}

fn rgb(red: i32, green: i32, blue: i32) -> u32 {
    let [red, green, blue] = [red, green, blue].map(|part| part.clamp(0, 255) as u32);
    red << 16 | green << 8 | blue
}

fn rainbow(place: i32, step: i32) -> u32 {
    let part = |shift: i32| 128 + sine(place + shift) / 32;
    rgb(part(0), part(step), part(2 * step))
}

#[derive(Clone, Copy)]
struct Star {
    x: i32,
    y: i32,
    depth: i32,
}

struct Show {
    canvas: Canvas,
    tunnel: Vec<[i32; 2]>,
    heat: Vec<u8>,
    stars: Vec<Star>,
    random: Random,
}

impl Show {
    fn new(canvas: Canvas) -> Self {
        let mut random = Random::new(0x1234_ABCD);
        let tunnel = (0..PIXELS as i32).map(|index| {
            let (x, y) = (index % WIDTH - WIDTH / 2, index / WIDTH - HEIGHT / 2);
            [angle_of(x, y) * 256 / 1024, 8192 / (root(x * x + y * y) + 1)]
        });
        let tunnel = tunnel.collect();
        let stars = (0..360).map(|_| {
            let [x, y] = random_direction(&mut random);
            Star { x, y, depth: random.below(2000) as i32 + 1 }
        });
        let stars = stars.collect();
        Self { canvas, tunnel, heat: vec![0; PIXELS], stars, random }
    }

    fn paint(&mut self, color: impl Fn(i32, i32) -> u32) {
        for (y, row) in (0..).zip(self.canvas.rows_mut()) {
            (0..).zip(row).for_each(|(x, pixel)| *pixel = color(x, y));
        }
    }

    fn paint_blocks(&mut self, color: impl Fn(i32, i32) -> u32) {
        let (rows, _) = self.canvas.pixels_mut().as_chunks_mut::<{ WIDTH as usize * 2 }>();
        for (y, rows) in (0..).step_by(2).zip(rows) {
            let (first, second) = rows.split_at_mut(WIDTH as usize);
            for (x, block) in (0..).step_by(2).zip(first.as_chunks_mut::<2>().0) {
                *block = [color(x, y); 2];
            }
            second.copy_from_slice(first);
        }
    }

    fn plasma(&mut self, tick: i32) {
        self.paint(|x, y| {
            let distance = root((x - WIDTH / 2).pow(2) + (y - HEIGHT / 2).pow(2));
            let waves = [y * 3 + tick, y - tick * 2, x * 3 + tick, (x + y) * 2 + tick, distance * 6 - tick * 3];
            rainbow((waves.into_iter().map(sine).sum::<i32>() >> 5) + tick, 341)
        });
    }

    fn tunnel(&mut self, tick: i32) {
        for (pixel, &[angle, depth]) in self.canvas.pixels_mut().iter_mut().zip(&self.tunnel) {
            let is_light = ((angle + (tick >> 1)) ^ (depth + tick)) & 64 != 0;
            let light = (if is_light { 255 } else { 60 } * depth.min(255)) >> 8;
            *pixel = rgb(light, (light * 3) >> 2, light >> 1);
        }
    }

    fn fire(&mut self) {
        const ROW: usize = WIDTH as usize;
        for x in 0..ROW {
            for row in [HEIGHT as usize - 1, HEIGHT as usize - 2] {
                self.heat[row * ROW + x] = if self.random.number() & 1 != 0 { 255 } else { 0 };
            }
        }
        for index in 0..PIXELS - 2 * ROW {
            let (row, x) = (index / ROW, index % ROW);
            let below = (row + 1) * ROW;
            let around = [below + x.saturating_sub(1), below + x, below + (x + 1).min(ROW - 1), index + 2 * ROW];
            let sum: u32 = around.into_iter().map(|index| u32::from(self.heat[index])).sum();
            self.heat[index] = ((sum * 13) >> 6).min(255) as u8;
        }
        for (pixel, &heat) in self.canvas.pixels_mut().iter_mut().zip(&self.heat) {
            let heat = i32::from(heat);
            *pixel = rgb(heat * 3, (heat - 80) * 3, (heat - 180) * 4);
        }
    }

    fn solid(&mut self, tick: i32) {
        self.canvas.pixels_mut().fill(rgb(6, 8, 20));
        let (pitch, yaw) = (tick, tick * 3 / 4);
        let corners = CORNERS.map(|[x, y, z]| {
            let across = (x * cosine(yaw) - z * sine(yaw)) >> 12;
            let ahead = (x * sine(yaw) + z * cosine(yaw)) >> 12;
            [across, (y * cosine(pitch) - ahead * sine(pitch)) >> 12, (y * sine(pitch) + ahead * cosine(pitch)) >> 12]
        });
        let shown = corners.map(|[x, y, z]| [WIDTH / 2 + x * 1400 / (z + 5200), HEIGHT / 2 + y * 1400 / (z + 5200)]);
        let depth = |face: usize| FACES[face].map(|corner| corners[corner][2]).iter().sum::<i32>();
        let mut order: [usize; FACES.len()] = core::array::from_fn(|face| face);
        for first in 0..order.len() {
            for other in first + 1..order.len() {
                if depth(order[other]) < depth(order[first]) {
                    order.swap(first, other);
                }
            }
        }
        for face in order {
            let [a, b, c] = FACES[face].map(|corner| shown[corner]);
            if (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) <= 0 {
                continue;
            }
            let light = face_light(FACES[face].map(|corner| corners[corner]));
            let face = face as i32;
            let color = rgb((light * (face * 11 + 60)) >> 8, (light * 200) >> 8, (light * (255 - face * 6)) >> 8);
            self.fill_triangle([a, b, c], color);
        }
    }

    fn fill_triangle(&mut self, mut corners: [[i32; 2]; 3], color: u32) {
        for (first, other) in [(0, 1), (0, 2), (1, 2)] {
            if corners[other][1] < corners[first][1] {
                corners.swap(first, other);
            }
        }
        let [a, b, c] = corners;
        if a[1] == c[1] {
            return;
        }
        let at = |from: [i32; 2], to: [i32; 2], y: i32| match to[1] - from[1] {
            0 => from[0],
            height => from[0] + (to[0] - from[0]) * (y - from[1]) / height,
        };
        for y in a[1].max(0)..=c[1].min(HEIGHT - 1) {
            let long = at(a, c, y);
            let short = if y < b[1] { at(a, b, y) } else { at(b, c, y) };
            let (start, end) = (long.min(short).max(0), long.max(short).min(WIDTH - 1));
            if start <= end {
                self.canvas.pixels_mut()[(y * WIDTH) as usize..][start as usize..=end as usize].fill(color);
            }
        }
    }

    fn stars(&mut self) {
        self.canvas.pixels_mut().fill(0);
        for star in &mut self.stars {
            star.depth -= 30;
            if star.depth <= 0 {
                let [x, y] = random_direction(&mut self.random);
                *star = Star { x, y, depth: 2000 };
            }
            let (x, y) = (WIDTH / 2 + star.x * 400 / star.depth, HEIGHT / 2 + star.y * 400 / star.depth);
            if !(0..WIDTH).contains(&x) || !(0..HEIGHT).contains(&y) {
                continue;
            }
            let light = 255 - star.depth * 255 / 2000;
            let color = rgb(light, light, light + 40);
            let mut surface = self.canvas.surface();
            surface.set_pixel(x, y, color);
            if star.depth < 700 {
                surface.set_pixel(x + 1, y, color);
                surface.set_pixel(x, y + 1, color);
            }
        }
    }

    fn blobs(&mut self, tick: i32) {
        let blobs: [[i32; 2]; 6] = core::array::from_fn(|index| {
            let index = index as i32;
            [
                WIDTH / 2 + cosine(tick * (index + 1) + index * 120) * (WIDTH / 2 - 40) / 4096,
                HEIGHT / 2 + sine(tick * (index + 2) + index * 200) * (HEIGHT / 2 - 40) / 4096,
            ]
        });
        self.paint_blocks(|x, y| {
            let force = |[blob_x, blob_y]: [i32; 2]| 240_000 / ((x - blob_x).pow(2) + (y - blob_y).pow(2) + 80);
            match blobs.into_iter().map(force).sum::<i32>() {
                force if force < 90 => rgb(force / 3, 0, force),
                force => rgb(force, (force - 90) * 2, (force - 160) * 3),
            }
        });
    }

    fn julia(&mut self, tick: i32) {
        const MOST_STEPS: i32 = 48;
        let [real, imaginary] = [cosine(tick), sine(tick + 90)].map(|part| part * 7 / 10);
        self.paint_blocks(|x, y| {
            let (mut a, mut b) = (((x - WIDTH / 2) * 12) >> 4, ((y - HEIGHT / 2) * 12) >> 4);
            for step in 0..MOST_STEPS {
                let [a_square, b_square] = [a, b].map(|part| (i64::from(part) * i64::from(part)) >> 12);
                if a_square + b_square > 4 << 12 {
                    return rainbow(step * 5 + tick, 200);
                }
                b = ((i64::from(a) * i64::from(b)) >> 11) as i32 + imaginary;
                a = (a_square - b_square) as i32 + real;
            }
            0
        });
    }

    fn message(&mut self, tick: i32) {
        const SCALE: i32 = 4;
        const LETTER: i32 = 8 * SCALE + SCALE;
        const TOP: i32 = HEIGHT - 8 * SCALE - 16;
        let whole = MESSAGE.len() as i32 * LETTER;
        let start = tick * 5 % whole;
        for x in 0..WIDTH {
            let place = (x + start) % whole;
            let (letter, column) = (glyph(MESSAGE[(place / LETTER) as usize]), place % LETTER / SCALE);
            let wave = (sine(x * 8 + tick * 6) * 28) >> 12;
            for (row, bits) in (0..).zip(letter) {
                if column < 8 && bits & 0x80 >> column != 0 {
                    let area = draw::Rect::new(x, TOP + row * SCALE + wave, 1, SCALE);
                    self.canvas.surface().fill(area, rgb(255, 220 - row * 12, 80 + row * 16));
                }
            }
        }
    }

    fn fade(&mut self, light: i32) {
        for pixel in self.canvas.pixels_mut() {
            *pixel = u32::from_be_bytes(pixel.to_be_bytes().map(|byte| (i32::from(byte) * light / 256) as u8));
        }
    }

    fn effect(&mut self, number: usize, tick: i32) {
        match number {
            0 => self.plasma(tick),
            1 => self.tunnel(tick),
            2 => self.fire(),
            3 => self.solid(tick),
            4 => self.stars(),
            5 => self.blobs(tick),
            _ => self.julia(tick),
        }
    }
}

const EFFECTS: usize = 7;

fn random_direction(random: &mut Random) -> [i32; 2] {
    [0; 2].map(|_| random.below(4000) as i32 - 2000)
}

fn face_light([a, b, c]: [[i32; 3]; 3]) -> i32 {
    let [u, v] = [b, c].map(|corner| [corner[0] - a[0], corner[1] - a[1], corner[2] - a[2]]);
    let normal = [(1, 2), (2, 0), (0, 1)].map(|(first, second)| (u[first] * v[second] - u[second] * v[first]) >> 10);
    let size = root(normal.iter().map(|part| part.wrapping_mul(*part)).fold(0, i32::wrapping_add)) + 1;
    ((normal[0] + normal[1] - normal[2]) * 200 / size).max(0) + 40
}

const CORNERS: [[i32; 3]; 12] = [
    [-1000, 1618, 0],
    [1000, 1618, 0],
    [-1000, -1618, 0],
    [1000, -1618, 0],
    [0, -1000, 1618],
    [0, 1000, 1618],
    [0, -1000, -1618],
    [0, 1000, -1618],
    [1618, 0, -1000],
    [1618, 0, 1000],
    [-1618, 0, -1000],
    [-1618, 0, 1000],
];
const FACES: [[usize; 3]; 20] = [
    [0, 11, 5],
    [0, 5, 1],
    [0, 1, 7],
    [0, 7, 10],
    [0, 10, 11],
    [1, 5, 9],
    [5, 11, 4],
    [11, 10, 2],
    [10, 7, 6],
    [7, 1, 8],
    [3, 9, 4],
    [3, 4, 2],
    [3, 2, 6],
    [3, 6, 8],
    [3, 8, 9],
    [4, 9, 5],
    [2, 4, 11],
    [6, 2, 10],
    [8, 6, 7],
    [9, 8, 1],
];

fn run() -> Result<(), canvas::Error> {
    let canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    console::show_caret(false);
    let mut show = Show::new(canvas);
    let start = uptime_ms();
    let (mut current, mut current_start) = (0, start);
    loop {
        match poll_key() {
            Some(b'q' | b'Q' | ESCAPE) => return Ok(()),
            Some(b' ') => (current, current_start) = ((current + 1) % EFFECTS, uptime_ms()),
            Some(key @ b'1'..=b'7') => (current, current_start) = (usize::from(key - b'1'), uptime_ms()),
            _ => {}
        }
        let now = uptime_ms();
        if now - current_start >= EFFECT_MS {
            (current, current_start) = ((current + 1) % EFFECTS, now);
        }
        let shown_ms = now - current_start;
        let tick = ((now - start) / MS_PER_TICK) as i32;
        show.effect(current, tick);
        let edge_ms = shown_ms.min(EFFECT_MS - shown_ms);
        if edge_ms < FADE_MS {
            show.fade((edge_ms * 256 / FADE_MS) as i32);
        }
        show.message(tick);
        show.canvas.show();
        sleep_ms(20);
    }
}

ulib::main!(run);
