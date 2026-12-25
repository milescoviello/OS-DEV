use draw::{Rect, Surface};

pub const TOP: u32 = 0x23_2D33;
pub const BOTTOM: u32 = 0x16_1D21;
pub const BRIGHT_EDGE: u32 = 0x3C_4A50;
pub const DARK_EDGE: u32 = 0x0E_1316;
pub const SCREEN: u32 = 0x0A_0F0C;
pub const SCAN_LINE: u32 = 0x0D_140F;
pub const AMBER: u32 = 0xFF_B23E;
pub const DARK_AMBER: u32 = 0x7A_521A;
pub const GREEN: u32 = 0x46_E0A0;
pub const LABEL: u32 = 0xC6_D0CC;
pub const DIM: u32 = 0x6E_827F;

fn mix(from: u32, to: u32, part: i32, whole: i32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let channel = |color: u32| (color >> shift & 0xFF) as i32;
        color | ((channel(from) * (whole - part) + channel(to) * part) / whole).cast_unsigned() << shift
    })
}

pub trait Faceplate {
    fn faceplate(&mut self, size: [i32; 2]);
    fn edges(&mut self, area: [i32; 4], colors: [u32; 2]);
    fn raised(&mut self, area: [i32; 4]);
    fn sunken(&mut self, area: [i32; 4]);
    fn screen(&mut self, area: [i32; 4]);
    fn lamp(&mut self, at: [i32; 2]);
    fn heading(&mut self, x: i32, text: &str, width: i32);
    fn button(&mut self, at: [i32; 2], text: &str);
    fn write(&mut self, at: [i32; 2], text: impl AsRef<[u8]>, color: u32);
    fn write_glowing(&mut self, at: [i32; 2], text: impl AsRef<[u8]>, scale: i32, colors: [u32; 2]);
}

impl Faceplate for Surface<'_> {
    fn faceplate(&mut self, [width, height]: [i32; 2]) {
        for y in 0..height {
            self.fill(Rect::new(0, y, width, 1), mix(TOP, BOTTOM, y, height - 1));
        }
        self.raised([0, 0, width, height]);
    }

    fn edges(&mut self, [x, y, width, height]: [i32; 4], [top_left, bottom_right]: [u32; 2]) {
        self.fill(Rect::new(x, y, width, 1), top_left);
        self.fill(Rect::new(x, y, 1, height), top_left);
        self.fill(Rect::new(x, y + height - 1, width, 1), bottom_right);
        self.fill(Rect::new(x + width - 1, y, 1, height), bottom_right);
    }

    fn raised(&mut self, area: [i32; 4]) {
        self.edges(area, [BRIGHT_EDGE, DARK_EDGE]);
    }

    fn sunken(&mut self, area: [i32; 4]) {
        self.edges(area, [DARK_EDGE, BRIGHT_EDGE]);
    }

    fn screen(&mut self, [x, y, width, height]: [i32; 4]) {
        self.fill(Rect::new(x, y, width, height), SCREEN);
        for line in (3..height - 1).step_by(3) {
            self.fill(Rect::new(x + 1, y + line, width - 2, 1), SCAN_LINE);
        }
        self.sunken([x, y, width, height]);
    }

    fn lamp(&mut self, [x, y]: [i32; 2]) {
        self.fill(Rect::new(x, y, 9, 9), DARK_EDGE);
        self.fill(Rect::new(x + 1, y + 1, 7, 7), 0x1A_6E50);
        self.fill(Rect::new(x + 2, y + 2, 5, 5), GREEN);
        self.set_pixel(x + 3, y + 3, 0xCF_FFE8);
    }

    fn heading(&mut self, x: i32, text: &str, width: i32) {
        self.write([x, 10], text, LABEL);
        self.fill(Rect::new(x, 27, text.len() as i32 * 8 + 4, 2), DARK_AMBER);
        self.lamp([width - 24, 11]);
    }

    fn button(&mut self, [x, y]: [i32; 2], text: &str) {
        let width = text.len() as i32 * 8 + 16;
        self.fill(Rect::new(x, y, width, 18), 0x2C_383E);
        self.raised([x, y, width, 18]);
        self.write([x + 8, y + 1], text, GREEN);
    }

    fn write(&mut self, [x, y]: [i32; 2], text: impl AsRef<[u8]>, color: u32) {
        self.text(x, y, text.as_ref(), color, 1);
    }

    fn write_glowing(&mut self, [x, y]: [i32; 2], text: impl AsRef<[u8]>, scale: i32, [color, glow]: [u32; 2]) {
        self.text(x + 1, y + 1, text.as_ref(), glow, scale);
        self.text(x, y, text.as_ref(), color, scale);
    }
}
