use draw::{Rect, Surface};
use font::letters::{Letters, SMALL, STRONG, USUAL};

pub mod color {
    pub const BAR: u32 = 0x121215;
    pub const WINDOW: u32 = 0x17171B;
    pub const FIELD: u32 = 0x24232B;
    pub const LINE: u32 = 0x2C2B34;
    pub const LIGHT: u32 = 0xFFFFFF;
    pub const TEXT: u32 = 0xF0EEF6;
    pub const DIM_TEXT: u32 = 0x9B98A8;
    pub const FAINT_TEXT: u32 = 0x5F5C6C;
    pub const ACCENT: u32 = 0xB69CFF;
    pub const SELECTED: u32 = 0x352F47;
    pub const AMBER: u32 = 0xE9B44C;
    pub const RED: u32 = 0xE0506A;
    pub const NIGHT: u32 = 0x191830;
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
    pub const NOTHING: Self = Self::new(0, 0, 0, 0);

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

    pub fn holds(self, other: Self) -> bool {
        self.and(other) == other
    }

    pub fn overlaps(self, other: Self) -> bool {
        !self.and(other).is_empty()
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

    pub fn moved_inside(self, least: [i32; 2], [right, bottom]: [i32; 2]) -> Self {
        let x = self.x.min(right - self.width).max(least[0]);
        let y = self.y.min(bottom - self.height).max(least[1]);
        Self { x, y, ..self }
    }

    pub fn in_the_middle_of(self, [width, height]: [i32; 2]) -> Self {
        Self::new(self.x + (self.width - width) / 2, self.y + (self.height - height) / 2, width, height)
    }
}

impl From<Area> for Rect {
    fn from(area: Area) -> Self {
        Self::new(area.x, area.y, area.width, area.height)
    }
}

pub fn mix(from: u32, to: u32, part: i32, of: i32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let [from, to] = [from, to].map(|color| (color >> shift & 0xFF) as i32);
        color | ((from + (to - from) * part / of.max(1)) as u32) << shift
    })
}

const OPAQUE: u32 = 255;
const SEEN_THROUGH: u32 = 238;
const EDGE: u32 = 30;

pub trait Paint {
    fn bar(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32);
    fn write(&mut self, x: i32, y: i32, text: &[u8], color: u32, letters: &Letters);
    fn tile(&mut self, area: Area, radius: i32, color: u32);
    fn pane(&mut self, area: Area, radius: i32);
    fn highlight(&mut self, area: Area, radius: i32);

    fn label(&mut self, x: i32, y: i32, text: &[u8], color: u32) {
        self.write(x, y, text, color, &USUAL);
    }

    fn heading(&mut self, x: i32, y: i32, text: &[u8], color: u32) {
        self.write(x, y, text, color, &STRONG);
    }

    fn note(&mut self, x: i32, y: i32, text: &[u8], color: u32) {
        self.write(x, y, text, color, &SMALL);
    }

    fn write_within(&mut self, [x, y]: [i32; 2], width: i32, text: &[u8], color: u32, letters: &Letters) {
        let (shown, is_cut) = letters.fitting(text, width);
        self.write(x, y, shown, color, letters);
        if is_cut {
            self.write(x + letters.width(shown), y, b"...", color, letters);
        }
    }

    fn gauge(&mut self, area: Area, percent: i32) {
        let color = match percent {
            ..70 => color::ACCENT,
            70..90 => color::AMBER,
            _ => color::RED,
        };
        let radius = area.height / 2;
        self.tile(area, radius, color::FIELD);
        self.tile(Area { width: (area.width * percent / 100).max(area.height), ..area }, radius, color);
    }
}

impl Paint for Surface<'_> {
    fn bar(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        self.fill(Rect::new(x, y, width, height), color);
    }

    fn write(&mut self, x: i32, y: i32, text: &[u8], color: u32, letters: &Letters) {
        self.letters(x, y, text, color, letters);
    }

    fn tile(&mut self, area: Area, radius: i32, color: u32) {
        self.rounded(area.into(), radius, color, OPAQUE);
    }

    fn pane(&mut self, area: Area, radius: i32) {
        const SIZE: i32 = 14;
        const DARKNESS: u32 = 90;
        self.shadow(Area { y: area.y + 4, ..area }.into(), radius, SIZE, DARKNESS);
        self.rounded(area.into(), radius, color::WINDOW, SEEN_THROUGH);
        self.rounded_outline(area.into(), radius, color::LIGHT, EDGE);
    }

    fn highlight(&mut self, area: Area, radius: i32) {
        const STRENGTH: u32 = 22;
        self.rounded(area.into(), radius, color::LIGHT, STRENGTH);
    }
}
