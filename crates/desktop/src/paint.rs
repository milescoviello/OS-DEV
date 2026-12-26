use draw::{Rect, Surface};

pub mod color {
    pub const VOID: u32 = 0x050208;
    pub const PANEL: u32 = 0x120A1F;
    pub const TITLE: u32 = 0x1A0F2E;
    pub const TITLE_LIGHT: u32 = 0x33224E;
    pub const MAGENTA: u32 = 0xFF2BD6;
    pub const CYAN: u32 = 0x2BE8FF;
    pub const VIOLET: u32 = 0x8B2BFF;
    pub const GREEN: u32 = 0x39FF88;
    pub const AMBER: u32 = 0xFFB02B;
    pub const DARK_AMBER: u32 = 0xB8860A;
    pub const RED: u32 = 0xFF2050;
    pub const TEXT: u32 = 0xD6F6FF;
    pub const DIM_TEXT: u32 = 0x7A6A99;
    pub const BORDER: u32 = 0x3A2255;
    pub const SELECTED: u32 = 0x3A1030;
}

pub const LETTER: i32 = font::WIDTH as i32;
pub const LINE: i32 = font::HEIGHT as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    pub fn right(self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(self) -> i32 {
        self.y + self.height
    }

    pub fn has(self, [x, y]: [i32; 2]) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }

    pub fn holds(self, other: Self) -> bool {
        self.and(other) == other
    }

    pub fn and(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (right, bottom) = (self.right().min(other.right()), self.bottom().min(other.bottom()));
        Self { x, y, width: (right - x).max(0), height: (bottom - y).max(0) }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub fn grown(self, by: i32) -> Self {
        Self::new(self.x - by, self.y - by, self.width + 2 * by, self.height + 2 * by)
    }

    pub fn moved_inside(self, least: i32, [right, bottom]: [i32; 2]) -> Self {
        let x = self.x.min(right - self.width).max(least);
        let y = self.y.min(bottom - self.height).max(least);
        Self { x, y, ..self }
    }
}

impl From<Area> for Rect {
    fn from(area: Area) -> Self {
        Self::new(area.x, area.y, area.width, area.height)
    }
}

pub fn mix(from: u32, to: u32, part: i32, of: i32) -> u32 {
    channels(from, to, |from, to| from + (to - from) * part / of.max(1))
}

pub fn dimmed(color: u32, percent: i32) -> u32 {
    channels(color, 0, |color, _| color * percent / 100)
}

fn channels(a: u32, b: u32, join: impl Fn(i32, i32) -> i32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let [a, b] = [a, b].map(|color| (color >> shift & 0xFF) as i32);
        color | (join(a, b) as u32) << shift
    })
}

pub trait Paint {
    fn bar(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32);
    fn label(&mut self, x: i32, y: i32, text: &[u8], color: u32);
    fn checkered(&mut self, area: Area, colors: [u32; 2]);

    fn outline(&mut self, area: Area, thickness: i32, color: u32) {
        let Area { x, y, width, height } = area;
        self.bar(x, y, width, thickness, color);
        self.bar(x, y + height - thickness, width, thickness, color);
        self.bar(x, y, thickness, height, color);
        self.bar(x + width - thickness, y, thickness, height, color);
    }

    fn glowing_border(&mut self, area: Area, color: u32) {
        self.outline(area.grown(1), 1, color::VOID);
        self.outline(area, 2, color);
    }

    fn corners(&mut self, area: Area, length: i32) {
        let Area { x, y, width, height } = area;
        for left in [x, x + width - length] {
            self.bar(left, y, length, 1, color::CYAN);
            self.bar(left, y + height - 1, length, 1, color::CYAN);
        }
        for top in [y, y + height - length] {
            self.bar(x, top, 1, length, color::CYAN);
            self.bar(x + width - 1, top, 1, length, color::CYAN);
        }
    }

    fn gauge(&mut self, area: Area, percent: i32) {
        let color = match percent {
            ..70 => color::GREEN,
            70..90 => color::AMBER,
            _ => color::RED,
        };
        self.bar(area.x, area.y, area.width, area.height, color::TITLE);
        self.bar(area.x, area.y, area.width * percent / 100, area.height, color);
        self.outline(area, 1, color::BORDER);
    }
}

impl Paint for Surface<'_> {
    fn bar(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        self.fill(Rect::new(x, y, width, height), color);
    }

    fn label(&mut self, x: i32, y: i32, text: &[u8], color: u32) {
        for (&character, column) in text.iter().zip(0..) {
            self.glyph(x + column * LETTER, y, character, color, None);
        }
    }

    fn checkered(&mut self, area: Area, colors: [u32; 2]) {
        let first = (area.x + area.y) as usize;
        self.paint(area.into(), |x, y| Some(colors[(first + x + y + 1) % 2]));
    }
}
