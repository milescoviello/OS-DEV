const UNKNOWN: u8 = b'?';

pub struct Surface<'a> {
    pixels: &'a mut [u32],
    width: usize,
}

impl<'a> Surface<'a> {
    pub fn new(pixels: &'a mut [u32], width: usize) -> Self {
        Self { pixels, width: width.max(1) }
    }

    pub fn width(&self) -> i32 {
        self.width as i32
    }

    pub fn height(&self) -> i32 {
        (self.pixels.len() / self.width) as i32
    }

    pub fn fill(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        let clip = |start: i32, len: i32, most: i32| {
            start.clamp(0, most) as usize..start.saturating_add(len).clamp(0, most) as usize
        };
        let columns = clip(x, width, self.width());
        if columns.is_empty() {
            return;
        }
        for row in clip(y, height, self.height()) {
            self.pixels[row * self.width..][columns.clone()].fill(color);
        }
    }

    pub fn outline(&mut self, x: i32, y: i32, width: i32, height: i32, color: u32) {
        self.fill(x, y, width, 1, color);
        self.fill(x, y + height - 1, width, 1, color);
        self.fill(x, y, 1, height, color);
        self.fill(x + width - 1, y, 1, height, color);
    }

    pub fn row(&mut self, x: i32, y: i32, colors: impl Iterator<Item = u32>) {
        if y < 0 || y >= self.height() {
            return;
        }
        let row = &mut self.pixels[y as usize * self.width..][..self.width];
        for (at, color) in (x..).zip(colors) {
            if let Some(pixel) = usize::try_from(at).ok().and_then(|at| row.get_mut(at)) {
                *pixel = color;
            }
        }
    }

    pub fn glyph(&mut self, x: i32, y: i32, byte: u8, color: u32, background: Option<u32>, scale: i32) {
        let glyph = font::glyph(if byte.is_ascii() { byte } else { UNKNOWN });
        for (row, bits) in (0..).zip(glyph) {
            for column in 0..font::WIDTH as i32 {
                let color = if bits & 0x80 >> column == 0 { background } else { Some(color) };
                if let Some(color) = color {
                    self.fill(x + column * scale, y + row * scale, scale, scale, color);
                }
            }
        }
    }

    pub fn text(&mut self, x: i32, y: i32, text: &[u8], color: u32, background: Option<u32>, scale: i32) {
        for (at, &byte) in (0..).zip(text) {
            self.glyph(x + at * font::WIDTH as i32 * scale, y, byte, color, background, scale);
        }
    }
}
