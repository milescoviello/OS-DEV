use alloc::vec::Vec;

use super::fixed::{Fixed, ONE, SHIFT, limited, mul, mul_unlimited};
use super::paint::{Paint, Ramp};
use crate::zeroed;

const MAX_POINTS: usize = 8192;
const MAX_PARTS: usize = 1024;
const MAX_CROSSINGS: usize = 4096;
const MAX_BRUSH: i32 = 16;
const MAX_TEXT_HEIGHT: i32 = 128;
const HALF: Fixed = ONE / 2;

#[derive(Clone, Copy)]
pub struct View {
    pub size: [i32; 2],
    pub origin: [Fixed; 2],
    pub scale: [Fixed; 2],
}

impl View {
    pub fn place(&self, point: [Fixed; 2]) -> [Fixed; 2] {
        [0, 1].map(|i| mul_unlimited(limited(i64::from(point[i]) - i64::from(self.origin[i])), self.scale[i]))
    }
}

pub struct Shape {
    points: Vec<[Fixed; 2]>,
    starts: Vec<usize>,
}

impl Shape {
    pub fn new() -> Option<Self> {
        let mut shape = Self { points: Vec::new(), starts: Vec::new() };
        shape.points.try_reserve_exact(MAX_POINTS).ok()?;
        shape.starts.try_reserve_exact(MAX_PARTS).ok()?;
        Some(shape)
    }

    pub fn clear(&mut self) {
        self.points.clear();
        self.starts.clear();
        self.begin();
    }

    pub fn begin(&mut self) {
        if self.starts.len() < MAX_PARTS {
            self.starts.push(self.points.len());
        }
    }

    pub fn push(&mut self, point: [Fixed; 2]) {
        if self.points.len() < MAX_POINTS {
            self.points.push(point.map(|value| limited(i64::from(value))));
        }
    }

    fn parts(&self) -> impl Iterator<Item = &[[Fixed; 2]]> {
        self.starts.iter().enumerate().map(|(part, &start)| {
            let end = self.starts.get(part + 1).copied().unwrap_or(self.points.len());
            &self.points[start..end]
        })
    }

    pub fn bounds(&self) -> ([Fixed; 2], [Fixed; 2]) {
        let bound = |start: Fixed, pick: fn(Fixed, Fixed) -> Fixed| {
            [0, 1].map(|i| self.points.iter().map(|point| point[i]).reduce(pick).unwrap_or(start))
        };
        (bound(0, Fixed::min), bound(0, Fixed::max))
    }
}

pub struct Canvas {
    pub view: View,
    pub pixels: Vec<[u8; 4]>,
    crossings: Vec<Fixed>,
}

impl Canvas {
    pub fn new(view: View) -> Option<Self> {
        let [width, height] = view.size.map(|side| side as usize);
        let mut crossings = Vec::new();
        crossings.try_reserve_exact(MAX_CROSSINGS).ok()?;
        Some(Self { view, pixels: zeroed(width * height)?, crossings })
    }

    fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: u8) {
        let [width, height] = self.view.size;
        if !(0..width).contains(&x) || !(0..height).contains(&y) || alpha == 0 {
            return;
        }
        let pixel = &mut self.pixels[(y * width + x) as usize];
        let alpha = i32::from(alpha);
        let [red, green, blue, below] = pixel.map(i32::from);
        let total = alpha + below * (255 - alpha) / 255;
        let mix = |new: u8, old: i32| {
            ((i32::from(new) * alpha + old * below * (255 - alpha) / 255) / total.max(1)).min(255) as u8
        };
        *pixel = [mix(rgb[0], red), mix(rgb[1], green), mix(rgb[2], blue), total.min(255) as u8];
    }

    fn cross(&mut self, shape: &Shape, y: Fixed) {
        self.crossings.clear();
        for part in shape.parts().filter(|part| part.len() > 1) {
            let next = part.iter().cycle().skip(1);
            for (&[from_x, from_y], &[to_x, to_y]) in part.iter().zip(next) {
                if !(from_y.min(to_y)..from_y.max(to_y)).contains(&y) || self.crossings.len() == MAX_CROSSINGS {
                    continue;
                }
                let along = (i64::from(y - from_y) << SHIFT) / i64::from(to_y - from_y);
                let across = (i64::from(to_x - from_x) * along) >> SHIFT;
                self.crossings.push((i64::from(from_x) + across) as Fixed);
            }
        }
        self.crossings.sort_unstable();
    }

    pub fn fill(&mut self, shape: &Shape, paint: Paint, ramp: Option<&Ramp>) {
        if !paint.visible || shape.points.len() < 3 {
            return;
        }
        let ([_, top], [_, bottom]) = shape.bounds();
        let [width, height] = self.view.size;
        for y in (top >> SHIFT).max(0)..((bottom >> SHIFT) + 1).min(height) {
            self.cross(shape, (y << SHIFT) + HALF);
            for pair in 0..self.crossings.len() / 2 {
                let [from, to] = [0, 1].map(|end| (self.crossings[pair * 2 + end] + HALF) >> SHIFT);
                for x in from.max(0)..to.min(width) {
                    let Some(ramp) = ramp else {
                        self.blend(x, y, paint.rgb, paint.alpha);
                        continue;
                    };
                    let [red, green, blue, alpha] = ramp.at(x, y);
                    let alpha = i32::from(alpha) * i32::from(paint.alpha) / 255;
                    self.blend(x, y, [red, green, blue], alpha as u8);
                }
            }
        }
    }

    fn dot(&mut self, x: i32, y: i32, radius: i32, paint: Paint) {
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= radius * radius {
                    self.blend(x + dx, y + dy, paint.rgb, paint.alpha);
                }
            }
        }
    }

    fn line(&mut self, from: [Fixed; 2], to: [Fixed; 2], radius: i32, paint: Paint) {
        let ([mut x, mut y], [end_x, end_y]) = (from.map(|value| value >> SHIFT), to.map(|value| value >> SHIFT));
        let (across, down) = ((end_x - x).abs(), (end_y - y).abs());
        let (step_x, step_y) = (if end_x < x { -1 } else { 1 }, if end_y < y { -1 } else { 1 });
        let [width, height] = self.view.size;
        let mut error = across - down;
        for _ in 0..(across + down + 2).min((width + height + 4) * 2) {
            self.dot(x, y, radius, paint);
            if x == end_x && y == end_y {
                break;
            }
            let twice = 2 * error;
            if twice > -down {
                error -= down;
                x += step_x;
            }
            if twice < across {
                error += across;
                y += step_y;
            }
        }
    }

    pub fn stroke(&mut self, shape: &Shape, paint: Paint, width: Fixed, closed: bool) {
        if !paint.visible || shape.points.len() < 2 {
            return;
        }
        let radius = (width >> (SHIFT + 1)).clamp(0, MAX_BRUSH);
        for part in shape.parts() {
            for ends in part.windows(2) {
                self.line(ends[0], ends[1], radius, paint);
            }
            if let ([first, _, ..], true) = (part, closed) {
                self.line(part[part.len() - 1], *first, radius, paint);
            }
        }
    }

    pub fn text(&mut self, text: impl Iterator<Item = u8>, at: [Fixed; 2], size: Fixed, paint: Paint) {
        if !paint.visible {
            return;
        }
        let [left, bottom] = self.view.place(at).map(|value| value >> SHIFT);
        let height = (mul(size, self.view.scale[1]) >> SHIFT).clamp(6, MAX_TEXT_HEIGHT);
        let width = height / 2;
        let edge = |step: usize, steps: usize, size: i32| step as i32 * size / steps as i32;
        for (i, byte) in text.enumerate() {
            let glyph = font::glyph(if byte.is_ascii() { byte } else { b'?' });
            let ink = |row: usize, column: usize| glyph[row] & 0x80 >> column != 0;
            for (row, column) in (0..font::HEIGHT).flat_map(|row| (0..font::WIDTH).map(move |column| (row, column))) {
                if !ink(row, column) {
                    continue;
                }
                for y in edge(row, font::HEIGHT, height)..edge(row + 1, font::HEIGHT, height) {
                    for x in edge(column, font::WIDTH, width)..edge(column + 1, font::WIDTH, width) {
                        self.blend(left + i as i32 * width + x, bottom - height + y, paint.rgb, paint.alpha);
                    }
                }
            }
        }
    }
}
