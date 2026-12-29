use font::letters::{self, Letters};

use crate::{Rect, Surface};

const LARGEST_RADIUS: usize = 24;
const OPAQUE: u32 = 255;

fn mix(below: u32, above: u32, part: u32) -> u32 {
    let mixed = |mask: u32| {
        let [below, above] = [below, above].map(|color| u64::from(color & mask));
        ((below * u64::from(256 - part) + above * u64::from(part)) >> 8) as u32 & mask
    };
    mixed(0xFF_00FF) | mixed(0x00_FF00)
}

/// From 0 to 256, so that everything stays exactly as it is.
fn share(coverage: u32, alpha: u32) -> u32 {
    let share = (coverage * alpha + 127) / 255;
    share + (share >> 7)
}

#[derive(Clone, Copy)]
struct Shape {
    area: Rect,
    radius: i32,
}

impl Shape {
    fn new(area: Rect, radius: i32) -> Self {
        let [width, height] = [area.right - area.left, area.bottom - area.top];
        Self { area, radius: radius.min(width / 2).min(height / 2).max(0) }
    }

    /// Everything is counted in halves of pixels, because the middle of a pixel is one.
    fn distance_in_64ths(&self, x: i32, y: i32) -> i32 {
        const HALVES: i32 = 32;
        let Rect { left, top, right, bottom } = self.area;
        let beside = (2 * x + 1 - left - right).abs() - (right - left) + 2 * self.radius;
        let above = (2 * y + 1 - top - bottom).abs() - (bottom - top) + 2 * self.radius;
        if beside <= 0 || above <= 0 {
            return (beside.max(above) - 2 * self.radius) * HALVES;
        }
        let square = (beside.pow(2) + above.pow(2)).cast_unsigned();
        (square * (HALVES * HALVES) as u32).isqrt().cast_signed() - 2 * self.radius * HALVES
    }

    fn coverage(&self, x: i32, y: i32) -> u32 {
        ((32 - self.distance_in_64ths(x, y)) * 4).clamp(0, 255) as u32
    }
}

pub struct Corners {
    shape: Shape,
    colors: [[u32; LARGEST_RADIUS * LARGEST_RADIUS]; 4],
}

impl Corners {
    fn places(shape: Shape) -> impl Iterator<Item = (usize, usize, i32, i32)> {
        let Shape { area, radius } = shape;
        let starts = [
            (area.left, area.top),
            (area.right - radius, area.top),
            (area.left, area.bottom - radius),
            (area.right - radius, area.bottom - radius),
        ];
        starts.into_iter().enumerate().flat_map(move |(corner, (left, top))| {
            (0..radius * radius).map(move |index| (corner, index as usize, left + index % radius, top + index / radius))
        })
    }
}

impl Surface<'_> {
    fn blend(&mut self, x: i32, y: i32, color: u32, part: u32) {
        if part != 0 && Rect::new(x, y, 1, 1).is_inside(self.visible) {
            let pixel = &mut self.pixels[y as usize * self.row + x as usize];
            *pixel = mix(*pixel, color, part);
        }
    }

    pub fn rounded(&mut self, area: Rect, radius: i32, color: u32, alpha: u32) {
        let shape = Shape::new(area, radius);
        let radius = shape.radius;
        let whole = share(OPAQUE, alpha);
        let mut fill = |area| {
            if alpha >= OPAQUE { self.fill(area, color) } else { self.change(area, |below| mix(below, color, whole)) }
        };
        let Rect { left, top, right, bottom } = area;
        fill(Rect::between([left + radius, top], [right - radius, top + radius]));
        fill(Rect::between([left, top + radius], [right, bottom - radius]));
        fill(Rect::between([left + radius, bottom - radius], [right - radius, bottom]));
        for (_, _, x, y) in Corners::places(shape) {
            self.blend(x, y, color, share(shape.coverage(x, y), alpha));
        }
    }

    pub fn rounded_outline(&mut self, area: Rect, radius: i32, color: u32, alpha: u32) {
        let shape = Shape::new(area, radius);
        let Rect { left, top, right, bottom } = area;
        let inside = Rect::between([left + 1, top + 1], [right - 1, bottom - 1]);
        let (inner, radius) = (Shape::new(inside, radius - 1), shape.radius);
        let whole = share(OPAQUE, alpha);
        for line in [
            Rect::between([left + radius, top], [right - radius, top + 1]),
            Rect::between([left + radius, bottom - 1], [right - radius, bottom]),
            Rect::between([left, top + radius], [left + 1, bottom - radius]),
            Rect::between([right - 1, top + radius], [right, bottom - radius]),
        ] {
            self.change(line, |below| mix(below, color, whole));
        }
        for (_, _, x, y) in Corners::places(shape) {
            let ring = shape.coverage(x, y).saturating_sub(inner.coverage(x, y));
            self.blend(x, y, color, share(ring, alpha));
        }
    }

    pub fn shadow(&mut self, area: Rect, radius: i32, size: i32, alpha: u32) {
        let shape = Shape::new(area, radius);
        let Rect { left, top, right, bottom } = area;
        let (reach, end) = (size + shape.radius, size * 64);
        let [upper, lower] = [top + shape.radius, bottom - shape.radius];
        for part in [
            Rect::between([left - size, top - size], [right + size, upper]),
            Rect::between([left - size, lower], [right + size, bottom + size]),
            Rect::between([left - size, upper], [left - size + reach, lower]),
            Rect::between([right + size - reach, upper], [right + size, lower]),
        ] {
            let seen = part.and(self.visible);
            if seen.is_empty() {
                continue;
            }
            for (y, x) in seen.rows().flat_map(|y| seen.columns().map(move |x| (y as i32, x as i32))) {
                let left = (end - shape.distance_in_64ths(x, y).max(0)).max(0) / size;
                self.blend(x, y, 0, share((left * left / 16).min(255) as u32, alpha));
            }
        }
    }

    pub fn keep_corners(&self, area: Rect, radius: i32) -> Corners {
        let shape = Shape::new(area, radius.min(LARGEST_RADIUS as i32));
        let mut colors = [[0; LARGEST_RADIUS * LARGEST_RADIUS]; 4];
        for (corner, index, x, y) in Corners::places(shape) {
            colors[corner][index] = self.pixel(x, y).unwrap_or(0);
        }
        Corners { shape, colors }
    }

    pub fn put_back_corners(&mut self, corners: &Corners) {
        for (corner, index, x, y) in Corners::places(corners.shape) {
            self.blend(x, y, corners.colors[corner][index], 256 - share(corners.shape.coverage(x, y), OPAQUE));
        }
    }

    pub fn letters(&mut self, x: i32, y: i32, text: &[u8], color: u32, letters: &Letters) {
        let mut start = x;
        for &character in text {
            let letter = letters.letter(character);
            let (left, top) = (start + letter.place[0], y + letter.place[1]);
            let height = letter.coverage.len() / letter.width.max(1);
            start += letter.advance;
            if !self.sees(Rect::new(left, top, letter.width as i32, height as i32)) {
                continue;
            }
            for (row, coverage) in (top..).zip(letter.coverage.chunks_exact(letter.width.max(1))) {
                for (column, &coverage) in (left..).zip(coverage) {
                    self.blend(column, row, color, share(coverage.into(), OPAQUE));
                }
            }
        }
    }

    pub fn cell(&mut self, x: i32, y: i32, character: u8, color: u32, background: u32) {
        let Some(cell) = letters::cell(character) else {
            return self.glyph(x, y, character, color, Some(background));
        };
        let area = Rect::new(x, y, font::WIDTH as i32, font::HEIGHT as i32);
        self.fill(area, background);
        if character == b' ' {
            return;
        }
        let shown = area.and(self.visible);
        let skipped = [shown.left - x, shown.top - y].map(|skipped| skipped.max(0) as usize);
        for (row, coverage) in self.rows(shown).zip(cell.iter().skip(skipped[1])) {
            for (pixel, &coverage) in row.iter_mut().zip(coverage.iter().skip(skipped[0])) {
                match coverage {
                    0 => {}
                    255 => *pixel = color,
                    _ => *pixel = mix(background, color, share(coverage.into(), OPAQUE)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [usize; 2] = [60, 40];

    fn drawn(run: impl FnOnce(&mut Surface)) -> [u32; SIZE[0] * SIZE[1]] {
        let mut pixels = [0x20_4060; SIZE[0] * SIZE[1]];
        run(&mut Surface::new(&mut pixels, SIZE, SIZE[0]).unwrap());
        pixels
    }

    #[test]
    fn everything_and_nothing_stay_exact() {
        assert_eq!((share(255, 255), share(0, 255), share(255, 0)), (256, 0, 0));
        assert_eq!((mix(0x12_3456, 0xFE_DCBA, 256), mix(0x12_3456, 0xFE_DCBA, 0)), (0xFE_DCBA, 0x12_3456));
    }

    #[test]
    fn a_rounded_area_is_the_same_on_all_sides() {
        let pixels = drawn(|surface| surface.rounded(Rect::new(10, 5, 40, 30), 12, 0xFF_FFFF, 255));
        let at = |x: usize, y: usize| pixels[y * SIZE[0] + x];
        for (x, y) in (10..50).flat_map(|x| (5..35).map(move |y| (x, y))) {
            assert_eq!((at(x, y), at(x, y)), (at(59 - x, y), at(x, 39 - y)));
        }
        assert_eq!((at(10, 5), at(30, 5), at(10, 20), at(9, 20)), (0x20_4060, 0xFF_FFFF, 0xFF_FFFF, 0x20_4060));
    }

    #[test]
    fn corners_come_back_as_they_were() {
        let area = Rect::new(4, 4, 30, 30);
        let pixels = drawn(|surface| {
            let corners = surface.keep_corners(area, 10);
            surface.fill(area, 0xFF_0000);
            surface.put_back_corners(&corners);
        });
        assert_eq!(pixels, drawn(|surface| surface.rounded(area, 10, 0xFF_0000, 255)));
    }

    #[test]
    fn a_part_is_drawn_like_the_whole() {
        let draw = |surface: &mut Surface| {
            surface.shadow(Rect::new(12, 10, 30, 20), 8, 6, 120);
            surface.rounded(Rect::new(12, 10, 30, 20), 8, 0x80_90A0, 200);
            surface.rounded_outline(Rect::new(12, 10, 30, 20), 8, 0xFF_FFFF, 40);
            surface.letters(14, 12, b"Wily", 0xFF_FFFF, &letters::USUAL);
        };
        let whole = drawn(draw);
        let parts = drawn(|surface| {
            for (x, y) in (0..60).step_by(7).flat_map(|x| (0..40).step_by(9).map(move |y| (x, y))) {
                draw(&mut surface.part(Rect::new(x, y, 7, 9)));
            }
        });
        assert_eq!(whole, parts);
    }
}
