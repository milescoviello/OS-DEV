#![no_std]
#![forbid(unsafe_code)]

mod smooth;

use core::ops::Range;

use font::{HEIGHT, WIDTH};

pub use smooth::Corners;

const RGB: u32 = 0xFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    pub const EVERYTHING: Self = Self::between([0, 0], [i32::MAX, i32::MAX]);

    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self::between([x, y], [x.saturating_add(width), y.saturating_add(height)])
    }

    pub const fn between([left, top]: [i32; 2], [right, bottom]: [i32; 2]) -> Self {
        Self { left, top, right, bottom }
    }

    pub fn and(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    pub fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    fn is_inside(self, other: Self) -> bool {
        self.and(other) == self
    }

    fn columns(self) -> Range<usize> {
        self.left as usize..self.right as usize
    }

    fn rows(self) -> Range<usize> {
        self.top as usize..self.bottom as usize
    }
}

fn widen<const SCALE: usize>(row: &mut [u32], source: &[u32]) {
    let (blocks, last) = row.as_chunks_mut::<SCALE>();
    blocks.iter_mut().zip(source).for_each(|(block, color)| *block = [color & RGB; SCALE]);
    if let Some(color) = source.get(blocks.len()) {
        last.fill(color & RGB);
    }
}

/// Colors with an alpha value are already multiplied with it.
pub struct Layer<'a> {
    pub pixels: &'a [u32],
    pub size: [usize; 2],
    pub row: usize,
    pub has_alpha: bool,
}

fn over(above: u32, below: u32) -> u32 {
    let hidden = 255 - (above >> 24);
    if hidden == 255 {
        return below;
    }
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let [above, below] = [above, below].map(|color| color >> shift & 0xFF);
        color | (above + below * hidden / 255).min(255) << shift
    })
}

fn draw_over(row: &mut [u32], source: &[u32]) {
    const BLOCK: usize = 8;
    const OPAQUE: u32 = 0xFF << 24;
    let len = row.len().min(source.len());
    let (blocks, last) = row[..len].as_chunks_mut::<BLOCK>();
    let (sources, last_source) = source[..len].as_chunks::<BLOCK>();
    for (pixels, colors) in blocks.iter_mut().zip(sources) {
        let least = colors.iter().fold(OPAQUE, |least, color| least & color);
        let most = colors.iter().fold(0, |most, color| most | color);
        if least == OPAQUE {
            *pixels = colors.map(|color| color & RGB);
        } else if most & OPAQUE != 0 {
            pixels.iter_mut().zip(colors).for_each(|(pixel, &color)| *pixel = over(color, *pixel));
        }
    }
    last.iter_mut().zip(last_source).for_each(|(pixel, &color)| *pixel = over(color, *pixel));
}

pub struct Surface<'a> {
    pixels: &'a mut [u32],
    row: usize,
    visible: Rect,
}

impl<'a> Surface<'a> {
    /// A row can be longer than what is visible of it, as on real displays.
    pub fn new(pixels: &'a mut [u32], [width, height]: [usize; 2], row: usize) -> Option<Self> {
        let is_large_enough = width <= row && pixels.len() >= row.checked_mul(height)?;
        let visible = Rect::new(0, 0, i32::try_from(width).ok()?, i32::try_from(height).ok()?);
        is_large_enough.then_some(Self { pixels, row, visible })
    }

    pub fn sees(&self, area: Rect) -> bool {
        !self.visible.and(area).is_empty()
    }

    pub fn clipped(self, clip: Rect) -> Self {
        Self { visible: self.visible.and(clip), ..self }
    }

    pub fn part(&mut self, area: Rect) -> Surface<'_> {
        Surface { pixels: self.pixels, row: self.row, visible: self.visible.and(area) }
    }

    fn rows(&mut self, area: Rect) -> impl Iterator<Item = &mut [u32]> {
        let area = area.and(self.visible);
        let (columns, rows) = if area.is_empty() { (0..0, 0..0) } else { (area.columns(), area.rows()) };
        let row = self.row;
        let pixels = &mut self.pixels[rows.start * row..rows.end * row];
        pixels.chunks_exact_mut(row.max(1)).map(move |pixels| &mut pixels[columns.clone()])
    }

    pub fn pixel(&self, x: i32, y: i32) -> Option<u32> {
        let is_visible = Rect::new(x, y, 1, 1).is_inside(self.visible);
        is_visible.then(|| self.pixels[y as usize * self.row + x as usize] & RGB)
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, color: u32) {
        if Rect::new(x, y, 1, 1).is_inside(self.visible) {
            self.pixels[y as usize * self.row + x as usize] = color;
        }
    }

    pub fn fill(&mut self, area: Rect, color: u32) {
        let area = area.and(self.visible);
        if !area.is_empty() {
            area.rows().for_each(|y| self.pixels[y * self.row..][area.columns()].fill(color));
        }
    }

    /// Bresenham's line. `start` is the first error, which decides between two pixels that are equally near.
    fn walk(&mut self, [mut x, mut y]: [i32; 2], end: [i32; 2], start: i32, scale: i32, color: u32) {
        let (across, down) = ((end[0] - x).abs(), (end[1] - y).abs());
        let (step_x, step_y) = (if end[0] < x { -1 } else { 1 }, if end[1] < y { -1 } else { 1 });
        let (least, most) = if scale == 1 { (-across, down) } else { (-down, across) };
        let mut error = start;
        loop {
            self.set_pixel(x, y, color);
            if [x, y] == end {
                return;
            }
            let before = error * scale;
            if before > least {
                error -= down;
                x += step_x;
            }
            if before < most {
                error += across;
                y += step_y;
            }
        }
    }

    pub fn thin_line(&mut self, from: [i32; 2], to: [i32; 2], color: u32) {
        let (across, down) = ((to[0] - from[0]).abs(), (to[1] - from[1]).abs());
        self.walk(from, to, if across > down { across } else { -down } / 2, 1, color);
    }

    pub fn thin_line_with_late_steps(&mut self, from: [i32; 2], to: [i32; 2], color: u32) {
        let (across, down) = ((to[0] - from[0]).abs(), (to[1] - from[1]).abs());
        self.walk(from, to, across - down, 2, color);
    }

    pub fn disc(&mut self, [x, y]: [i32; 2], radius: i32, color: u32) {
        let area = Rect::new(x - radius, y - radius, 2 * radius + 1, 2 * radius + 1);
        let from_middle = |place: usize| place as i32 - radius;
        self.paint(area, |x, y| (from_middle(x).pow(2) + from_middle(y).pow(2) <= radius.pow(2)).then_some(color));
    }

    pub fn paint(&mut self, area: Rect, mut color: impl FnMut(usize, usize) -> Option<u32>) {
        let shown = area.and(self.visible);
        if shown.is_empty() {
            return;
        }
        let (skipped_columns, skipped_rows) = ((shown.left - area.left) as usize, (shown.top - area.top) as usize);
        for (y, row) in self.rows(shown).enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                if let Some(color) = color(skipped_columns + x, skipped_rows + y) {
                    *pixel = color;
                }
            }
        }
    }

    pub fn change(&mut self, area: Rect, change: impl Fn(u32) -> u32) {
        self.rows(area).flatten().for_each(|pixel| *pixel = change(*pixel));
    }

    pub fn copy_picture(&mut self, x: i32, y: i32, picture: &[u32], [width, height]: [usize; 2], scale: usize) {
        if scale == 0 || width == 0 || picture.len() < width * height {
            return;
        }
        let area = Rect::new(x, y, (width * scale) as i32, (height * scale) as i32);
        let shown = area.and(self.visible);
        if shown.is_empty() {
            return;
        }
        let (skipped_columns, skipped_rows) = ((shown.left - area.left) as usize, (shown.top - area.top) as usize);
        let (skipped, hidden) = (skipped_columns / scale, skipped_columns % scale);
        for (index, y) in shown.rows().enumerate() {
            let start = y * self.row + shown.left as usize;
            let columns = start..start + shown.columns().len();
            let line = skipped_rows + index;
            if index > 0 && !line.is_multiple_of(scale) {
                self.pixels.copy_within(columns.start - self.row..columns.end - self.row, columns.start);
                continue;
            }
            let source = &picture[line / scale * width..][skipped..width];
            let row = &mut self.pixels[columns];
            if scale == 1 {
                row.iter_mut().zip(source).for_each(|(pixel, color)| *pixel = color & RGB);
                continue;
            }
            let (first, rest) = row.split_at_mut((scale - hidden).min(row.len()));
            first.fill(source[0] & RGB);
            let source = &source[1..];
            match scale {
                2 => widen::<2>(rest, source),
                3 => widen::<3>(rest, source),
                4 => widen::<4>(rest, source),
                _ => rest.chunks_mut(scale).zip(source).for_each(|(pixels, color)| pixels.fill(color & RGB)),
            }
        }
    }

    pub fn draw_layer(&mut self, x: i32, y: i32, layer: &Layer) {
        let [width, height] = layer.size;
        let area = Rect::new(x, y, width as i32, height as i32);
        let shown = area.and(self.visible);
        if shown.is_empty() {
            return;
        }
        let (skipped_columns, skipped_rows) = ((shown.left - area.left) as usize, (shown.top - area.top) as usize);
        let rows = layer.pixels.chunks(layer.row.max(1)).skip(skipped_rows);
        for (row, source) in self.rows(shown).zip(rows) {
            let source = source.get(skipped_columns..).unwrap_or_default();
            if layer.has_alpha {
                draw_over(row, source);
            } else {
                row.iter_mut().zip(source).for_each(|(pixel, color)| *pixel = color & RGB);
            }
        }
    }

    pub fn glyph(&mut self, x: i32, y: i32, character: u8, color: u32, background: Option<u32>) {
        let glyph = font::glyph(character);
        let area = Rect::new(x, y, WIDTH as i32, HEIGHT as i32);
        self.paint(area, |x, y| if glyph[y] & 0x80 >> x != 0 { Some(color) } else { background });
    }

    pub fn text(&mut self, x: i32, y: i32, text: &[u8], color: u32, scale: i32) {
        let mut left = x;
        for &character in text {
            for (row, bits) in font::glyph(character).iter().enumerate() {
                for column in (0..WIDTH).filter(|column| bits & 0x80 >> column != 0) {
                    let (x, y) = (left + column as i32 * scale, y + row as i32 * scale);
                    self.fill(Rect::new(x, y, scale, scale), color);
                }
            }
            left += WIDTH as i32 * scale;
        }
    }

    pub fn scroll_up(&mut self, lines: usize, background: u32) {
        let end = self.visible.bottom.max(0) as usize * self.row;
        let start = (lines * self.row).min(end);
        self.pixels.copy_within(start..end, 0);
        self.pixels[end - start..end].fill(background);
    }

    /// Only copies the rows that differ from `shown`, because writing to a display is slow.
    pub fn copy_changes(&mut self, picture: &[u32], shown: &mut [u32]) {
        let width = self.visible.right.max(0) as usize;
        let rows = picture.chunks_exact(width.max(1)).zip(shown.chunks_exact_mut(width.max(1)));
        for (row, (new, shown)) in self.rows(Rect::EVERYTHING).zip(rows) {
            if new != shown {
                row.copy_from_slice(new);
                shown.copy_from_slice(new);
            }
        }
    }

    pub fn copy_part(&mut self, picture: &[u32], area: Rect) {
        let width = self.visible.right.max(0) as usize;
        let shown = area.and(self.visible);
        if shown.is_empty() {
            return;
        }
        for (y, row) in shown.rows().zip(self.rows(shown)) {
            row.copy_from_slice(&picture[y * width..][shown.columns()]);
        }
    }

    pub fn sample(&self, most: [usize; 2]) -> ([usize; 2], impl Fn(usize, usize) -> u32) {
        let whole = [self.visible.right, self.visible.bottom].map(|size| size.max(0) as usize);
        let size = [whole[0].min(most[0]), whole[1].min(most[1])];
        let [across, down] = [whole[0] / size[0].max(1), whole[1] / size[1].max(1)];
        let (pixels, row) = (&*self.pixels, self.row);
        (size, move |x, y| pixels[y * down * row + x * across])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_like_its_pixels() {
        let alphas = [255, 255, 255, 255, 0, 0, 0, 0, 128, 0, 255, 1];
        let above: [u32; 48] = core::array::from_fn(|index| {
            let alpha = alphas[index / 4];
            alpha << 24 | (alpha / 2) << 16 | (index as u32).min(alpha) << 8 | (alpha / 3)
        });
        let below: [u32; 48] = core::array::from_fn(|index| index as u32 * 0x01_0305);
        for (start, end) in (0..9).flat_map(|start| (30..=48).map(move |end| (start, end))) {
            let mut row = below;
            draw_over(&mut row[start..end], &above[start..end]);
            for index in 0..48 {
                let is_drawn = (start..end).contains(&index);
                assert_eq!(row[index], if is_drawn { over(above[index], below[index]) } else { below[index] });
            }
        }
    }
}
