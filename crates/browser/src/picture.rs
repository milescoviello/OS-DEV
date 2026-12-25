use alloc::vec;
use alloc::vec::Vec;

use image::Image;
use js::{Drawing, Shape};
use web::{attributes, color, entity};

use crate::platform::Platform;

const MAX_PICTURES: usize = 6;
const MAX_FILE: usize = 128 << 10;
const MAX_LABEL: usize = 36;
const MAX_PEN: i32 = 40;
const BASELINE: i32 = 13;

struct Canvas {
    id: Vec<u8>,
    slot: usize,
}

#[derive(Default)]
pub struct Pictures {
    slots: Vec<Image>,
    canvases: Vec<Canvas>,
    pub loaded: Vec<(Vec<u8>, Vec<u8>)>,
}

pub fn source(tag: &[u8]) -> Option<&[u8]> {
    let filled = |name| attributes::find(tag, name).filter(|value| !value.is_empty());
    let from_set = || {
        let mut names = filled(b"srcset")?.split(|&byte| crate::html::is_space(byte) || byte == b',');
        names.find(|name| !name.is_empty())
    };
    let lazy = || [&b"data-src"[..], b"data-original", b"data-lazy-src"].into_iter().find_map(filled);
    filled(b"src").or_else(from_set).or_else(lazy)
}

pub fn decoded_label(mut text: &[u8]) -> Vec<u8> {
    let mut label = Vec::new();
    while let Some(&first) = text.first()
        && label.len() < MAX_LABEL
    {
        let (byte, len) = if first == b'&' { entity::decode(text).unwrap_or((first, 1)) } else { (first, 1) };
        label.push(byte);
        text = &text[len..];
    }
    label
}

fn base64(text: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    let (mut bits, mut count) = (0_u32, 0);
    for &byte in text.iter().filter(|&&byte| !crate::html::is_space(byte)) {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => break,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    bytes
}

fn data_url(source: &[u8]) -> Option<Vec<u8>> {
    let rest = source.strip_prefix(b"data:")?;
    let comma = rest.iter().position(|&byte| byte == b',')?;
    let is_base64 = rest[..comma].windows(7).any(|window| window == b";base64");
    is_base64.then(|| base64(&rest[comma + 1..]))
}

impl Pictures {
    pub fn start(&mut self) {
        self.slots.clear();
        self.canvases.clear();
    }

    pub fn get(&self, slot: usize) -> Option<&Image> {
        self.slots.get(slot)
    }

    fn add(&mut self, picture: Option<Image>) -> Option<usize> {
        self.slots.push(picture.filter(|_| self.slots.len() < MAX_PICTURES)?);
        Some(self.slots.len() - 1)
    }

    pub fn add_canvas(&mut self, id: &[u8], width: i32, height: i32) -> Option<usize> {
        let (width, height) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
        let slot = self.add(Some(Image { width, height, rgba: vec![0xFF; width * height * 4] }))?;
        if !id.is_empty() {
            self.canvases.push(Canvas { id: id.to_vec(), slot });
        }
        Some(slot)
    }

    pub fn find(&mut self, source: &[u8], platform: &mut impl Platform, with_loaded: bool) -> Option<usize> {
        if self.slots.len() >= MAX_PICTURES {
            return None;
        }
        if let Some(name) = source.strip_prefix(b"file:") {
            let file = platform.read_file(name, MAX_FILE)?;
            return self.add(image::decode(&file));
        }
        if let Some(data) = data_url(source) {
            return self.add(image::decode(&data));
        }
        let (_, data) = self.loaded.iter().filter(|_| with_loaded).find(|(known, _)| known == source)?;
        let picture = image::decode(data);
        self.add(picture)
    }

    pub fn draw(&mut self, id: &[u8], drawing: &Drawing) {
        let slot = self.canvases.iter().find(|canvas| canvas.id == id).map(|canvas| canvas.slot);
        let Some(picture) = slot.and_then(|slot| self.slots.get_mut(slot)) else { return };
        let color =
            if drawing.shape == Shape::ClearedRectangle { 0xFF_FFFF } else { color::parse(drawing.color).unwrap_or(0) };
        let [_, red, green, blue] = color.to_be_bytes();
        let mut pen = Pen { picture, color: [red, green, blue, 0xFF], width: drawing.line_width.clamp(1, MAX_PEN) };
        let [a, b, c, d] = drawing.numbers;
        match drawing.shape {
            Shape::FilledRectangle | Shape::ClearedRectangle => pen.fill(a, b, c, d),
            Shape::Rectangle => pen.outline(a, b, c, d),
            Shape::Line => pen.line((a, b), (c, d)),
            Shape::Text => pen.text(a, b, drawing.text.unwrap_or(b"")),
            Shape::Circle => pen.circle(a, b, c.saturating_abs()),
        }
    }
}

struct Pen<'a> {
    picture: &'a mut Image,
    color: [u8; 4],
    width: i32,
}

impl Pen<'_> {
    fn size(&self) -> (i32, i32) {
        (self.picture.width as i32, self.picture.height as i32)
    }

    fn pixel(&mut self, x: i32, y: i32) {
        let (width, height) = self.size();
        if (0..width).contains(&x) && (0..height).contains(&y) {
            let at = y as usize * self.picture.width + x as usize;
            self.picture.rgba.as_chunks_mut().0[at] = self.color;
        }
    }

    fn dot(&mut self, x: i32, y: i32) {
        let before = self.width / 2;
        for dy in -before..self.width - before {
            for dx in -before..self.width - before {
                self.pixel(x.saturating_add(dx), y.saturating_add(dy));
            }
        }
    }

    fn fill(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let (most_x, most_y) = self.size();
        for y in y.max(0)..y.saturating_add(height).min(most_y) {
            for x in x.max(0)..x.saturating_add(width).min(most_x) {
                self.pixel(x, y);
            }
        }
    }

    fn near(&self, from: i32, to: i32, most: i32) -> core::ops::RangeInclusive<i32> {
        from.max(-MAX_PEN)..=to.min(most.saturating_add(MAX_PEN))
    }

    fn outline(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let (most_x, most_y) = self.size();
        let (right, bottom) = (x.saturating_add(width).saturating_sub(1), y.saturating_add(height).saturating_sub(1));
        for along in self.near(x, right, most_x) {
            self.dot(along, y);
            self.dot(along, bottom);
        }
        for along in self.near(y, bottom, most_y) {
            self.dot(x, along);
            self.dot(right, along);
        }
    }

    fn line(&mut self, from: (i32, i32), to: (i32, i32)) {
        const MOST: i32 = 1 << 14;
        let clamp = |(x, y): (i32, i32)| (x.clamp(-MOST, MOST), y.clamp(-MOST, MOST));
        let ((mut x, mut y), to) = (clamp(from), clamp(to));
        let (width, height) = ((to.0 - x).abs(), (to.1 - y).abs());
        let (step_x, step_y) = (if to.0 < x { -1 } else { 1 }, if to.1 < y { -1 } else { 1 });
        let mut error = if width > height { width } else { -height } / 2;
        loop {
            self.dot(x, y);
            if (x, y) == to {
                return;
            }
            let before = error;
            if before > -width {
                error -= height;
                x += step_x;
            }
            if before < height {
                error += width;
                y += step_y;
            }
        }
    }

    fn text(&mut self, x: i32, y: i32, text: &[u8]) {
        for (at, &byte) in text.iter().enumerate() {
            let left = x.saturating_add((at * font::WIDTH) as i32);
            for (row, bits) in (0..).zip(font::glyph(byte)) {
                for column in (0..font::WIDTH as i32).filter(|column| bits & 0x80 >> column != 0) {
                    self.pixel(left.saturating_add(column), y.saturating_sub(BASELINE).saturating_add(row));
                }
            }
        }
    }

    fn circle(&mut self, x: i32, y: i32, radius: i32) {
        let (x, y) = (x.clamp(-10_000, 10_000), y.clamp(-10_000, 10_000));
        let (mut far, mut near, mut error) = (radius.min(10_000), 0, 1 - radius.min(10_000));
        while far >= near {
            for (dx, dy) in [(far, near), (near, far)] {
                for (dx, dy) in [(dx, dy), (-dx, dy), (dx, -dy), (-dx, -dy)] {
                    self.dot(x + dx, y + dy);
                }
            }
            near += 1;
            if error < 0 {
                error += 2 * near + 1;
            } else {
                far -= 1;
                error += 2 * (near - far) + 1;
            }
        }
    }
}
