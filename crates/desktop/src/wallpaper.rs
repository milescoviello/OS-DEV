use alloc::vec::Vec;

use draw::{Rect, Surface};

use crate::paint::{color, dimmed, mix};

const HORIZON: u32 = 0x2A0A3E;
const GROUND: u32 = 0x03010A;

pub fn filled(count: usize, color: u32) -> Option<Vec<u32>> {
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).ok()?;
    pixels.resize(count, color);
    Some(pixels)
}

pub fn draw(size: [usize; 2]) -> Option<Vec<u32>> {
    let mut pixels = filled(size[0] * size[1], GROUND)?;
    let mut surface = Surface::new(&mut pixels, size, size[0])?;
    let [width, height] = size.map(|size| size as i32);
    let horizon = height * 58 / 100;
    draw_sky(&mut surface, horizon);
    draw_sun(&mut surface, [width / 2, horizon], height * 18 / 100);
    draw_ground(&mut surface, [width, height], horizon);
    for y in (0..height).step_by(3) {
        surface.change(Rect::new(0, y, width, 1), |color| dimmed(color, 80));
    }
    Some(pixels)
}

fn draw_sky(surface: &mut Surface, horizon: i32) {
    surface.paint(Rect::new(0, 0, i32::MAX, horizon), |x, y| {
        let sky = mix(color::VOID, HORIZON, y as i32, horizon - 1);
        let noise = (x as u32).wrapping_mul(374_761_393).wrapping_add((y as u32).wrapping_mul(668_265_263));
        let noise = (noise ^ noise >> 13).wrapping_mul(1_274_126_177);
        let is_star = noise % 1700 < 3;
        let brightness = (90 + (noise % 130) as i32) * (horizon - y as i32) / horizon;
        Some(if is_star { brightened(sky, brightness) } else { sky })
    });
}

fn brightened(color: u32, by: i32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |sum, shift| sum | (((color >> shift & 0xFF) as i32 + by).min(255) as u32) << shift)
}

fn draw_sun(surface: &mut Surface, [middle, horizon]: [i32; 2], radius: i32) {
    let square = i64::from(radius).pow(2);
    surface.paint(Rect::new(0, 0, i32::MAX, horizon), |x, y| {
        let distance = (x as i64 - i64::from(middle)).pow(2) + (y as i64 - i64::from(horizon)).pow(2);
        let ring = if distance < square { distance * 6 / square } else { 1 };
        let color = match ring {
            0 => color::MAGENTA,
            2 => color::CYAN,
            4 => color::VIOLET,
            _ => return None,
        };
        Some(dimmed(color, 34))
    });
}

fn draw_ground(surface: &mut Surface, [width, height]: [i32; 2], horizon: i32) {
    const ACROSS: i32 = 20;
    const DOWN: i32 = 12;
    surface.fill(Rect::new(0, horizon, width, 1), dimmed(color::MAGENTA, 44));
    surface.fill(Rect::new(0, horizon + 1, width, 1), dimmed(color::MAGENTA, 28));
    for index in 0..=ACROSS {
        let color = if index % 2 == 1 { color::VIOLET } else { color::CYAN };
        let from = [index * (width - 1) / ACROSS, height - 1];
        draw_line(surface, from, [width / 2, horizon], dimmed(color, 20));
    }
    for index in 1..=DOWN {
        let part = i64::from(index) * 1024 / i64::from(DOWN);
        let y = horizon + (i64::from(height - horizon) * (part * part) / (1024 * 1024)) as i32;
        surface.fill(Rect::new(0, y, width, 1), dimmed(mix(color::CYAN, color::VIOLET, index, DOWN), 24));
    }
}

fn draw_line(surface: &mut Surface, [mut x, mut y]: [i32; 2], to: [i32; 2], color: u32) {
    let (across, down) = (to[0] - x, to[1] - y);
    let (step_x, step_y) = (if across < 0 { -1 } else { 1 }, if down < 0 { -1 } else { 1 });
    let (across, down) = (across.abs(), down.abs());
    let mut error = if across > down { across } else { -down } / 2;
    loop {
        surface.set_pixel(x, y, color);
        if [x, y] == to {
            return;
        }
        let before = error;
        if before > -across {
            error -= down;
            x += step_x;
        }
        if before < down {
            error += across;
            y += step_y;
        }
    }
}

fn color_at(rgba: &[u8], [width, _]: [usize; 2], x: usize, y: usize) -> u32 {
    let pixel = &rgba[(y * width + x) * 4..];
    u32::from_be_bytes([0, pixel[0], pixel[1], pixel[2]])
}

pub fn stretched(rgba: &[u8], size: [usize; 2], to: [usize; 2]) -> Option<Vec<u32>> {
    let mut pixels = filled(to[0] * to[1], color::VOID)?;
    let whole = Rect::new(0, 0, to[0] as i32, to[1] as i32);
    let color = |x, y| Some(color_at(rgba, size, x * size[0] / to[0], y * size[1] / to[1]));
    Surface::new(&mut pixels, to, to[0])?.paint(whole, color);
    Some(pixels)
}

pub fn fit(rgba: &[u8], size: [usize; 2], out: &mut [u32], to: [usize; 2]) -> Option<()> {
    let mut shown = [to[0], to[0] * size[1] / size[0]];
    if shown[1] > to[1] {
        shown = [to[1] * size[0] / size[1], to[1]];
    }
    let shown = shown.map(|size| size.max(1));
    let mut surface = Surface::new(out, to, to[0])?;
    surface.fill(Rect::EVERYTHING, color::VOID);
    let [x, y] = [(to[0] - shown[0]) / 2, (to[1] - shown[1]) / 2].map(|start| start as i32);
    let color = |x, y| Some(color_at(rgba, size, x * size[0] / shown[0], y * size[1] / shown[1]));
    surface.paint(Rect::new(x, y, shown[0] as i32, shown[1] as i32), color);
    Some(())
}
