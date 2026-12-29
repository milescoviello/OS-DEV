use alloc::vec::Vec;

use draw::{Rect, Surface};

use crate::paint::{color, mix};

pub fn filled(count: usize, color: u32) -> Option<Vec<u32>> {
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).ok()?;
    pixels.resize(count, color);
    Some(pixels)
}

const SKY: [(i32, u32); 4] = [(0, 0x2B_2550), (300, 0x6F_56A6), (470, 0xC1_8FB6), (620, 0xF0_BFA8)];
const HILLS: [u32; 5] = [0x6D_5AA0, 0x54_467F, 0x3D_3463, 0x29_2548, 0x19_1830];
const FINE: i32 = 16;

fn wave(x: i32, length: i32) -> i32 {
    const HALF: i32 = 512;
    let place = (i64::from(x) * 1024 / i64::from(length)).rem_euclid(1024) as i32;
    let (part, sign) = if place < HALF { (place, 1) } else { (place - HALF, -1) };
    sign * part * (HALF - part)
}

fn noise(x: usize, y: usize) -> u32 {
    let mixed = (x as u32).wrapping_mul(374_761_393).wrapping_add((y as u32).wrapping_mul(668_265_263));
    (mixed ^ mixed >> 13).wrapping_mul(1_274_126_177) >> 24
}

fn sky(y: i32, height: i32) -> (u32, u32, i32) {
    let place = y * 1000 / height;
    let next = SKY.iter().position(|&(end, _)| end > place).unwrap_or(SKY.len() - 1).max(1);
    let ((start, from), (end, to)) = (SKY[next - 1], SKY[next]);
    (from, to, ((place - start) * 1024 / (end - start)).clamp(0, 1024))
}

/// Without the noise, wide bands of one color would be seen.
fn draw_sky(surface: &mut Surface, height: i32) {
    surface.paint(Rect::EVERYTHING, |x, y| {
        let (from, to, part) = sky(y as i32, height);
        Some(mix(from, to, (part + noise(x, y) as i32 / 8 - 16).clamp(0, 1024), 1024))
    });
}

fn top_of_hill(index: usize, x: i32, height: i32) -> i32 {
    const PARTS: i32 = 16_000;
    const HIGHEST: i64 = 256 * 256;
    let hill = index as i32;
    let x = (i64::from(x) * i64::from(PARTS) / i64::from(height)) as i32;
    let long = wave(x + hill * 5920, 22_240 - hill * 2400) * (57 - hill * 5);
    let short = wave(x + hill * 3360, 8000 - hill * 656) * (19 - hill * 2);
    let thousandths = i64::from(430 + hill * 110) * HIGHEST + i64::from(long + short);
    (thousandths * i64::from(height * FINE) / (1000 * HIGHEST)) as i32
}

fn draw_hill(surface: &mut Surface, index: usize, [width, height]: [i32; 2]) {
    const DEEPER: i32 = 260;
    let color = HILLS[index];
    let below = *HILLS.get(index + 1).unwrap_or(&color::NIGHT);
    for x in 0..width {
        let top = top_of_hill(index, x, height);
        let first = top.div_euclid(FINE);
        surface.change(Rect::new(x, first, 1, 1), |sky| mix(color, sky, top.rem_euclid(FINE), FINE));
        surface.paint(Rect::new(x, first + 1, 1, height), |_, down| {
            let part = (down as i32 * 1000 / height).min(DEEPER);
            Some(mix(color, below, part + noise(x as usize, down) as i32 / 32, DEEPER + 200))
        });
    }
}

pub fn draw(size: [usize; 2]) -> Option<Vec<u32>> {
    let mut pixels = filled(size[0] * size[1], color::NIGHT)?;
    let mut surface = Surface::new(&mut pixels, size, size[0])?;
    let [width, height] = size.map(|size| size as i32);
    draw_sky(&mut surface, height.max(1));
    (0..HILLS.len()).for_each(|index| draw_hill(&mut surface, index, [width, height.max(1)]));
    Some(pixels)
}

fn color_at(rgba: &[u8], [width, _]: [usize; 2], x: usize, y: usize) -> u32 {
    let pixel = &rgba[(y * width + x) * 4..];
    u32::from_be_bytes([0, pixel[0], pixel[1], pixel[2]])
}

pub fn stretched(rgba: &[u8], size: [usize; 2], to: [usize; 2]) -> Option<Vec<u32>> {
    let mut pixels = filled(to[0] * to[1], color::NIGHT)?;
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
    surface.fill(Rect::EVERYTHING, color::NIGHT);
    let [x, y] = [(to[0] - shown[0]) / 2, (to[1] - shown[1]) / 2].map(|start| start as i32);
    let color = |x, y| Some(color_at(rgba, size, x * size[0] / shown[0], y * size[1] / shown[1]));
    surface.paint(Rect::new(x, y, shown[0] as i32, shown[1] as i32), color);
    Some(())
}
