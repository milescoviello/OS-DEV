#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::Faceplate;
use programs::painting::flood;
use ulib::keys::{ESCAPE, Mouse, mouse};
use ulib::{Canvas, canvas, files, poll_key, sleep_ms};

const SIZE: [i32; 2] = [640, 420];
const TOOLBAR: i32 = 22;
const ART: Rect = Rect::new(0, TOOLBAR, SIZE[0], SIZE[1] - TOOLBAR);
const ROW: usize = SIZE[0] as usize;
const ART_START: usize = ROW * TOOLBAR as usize;
const SWATCH: i32 = 20;
const WIDEST: i32 = 24;
const WHITE: u32 = 0xFF_FFFF;
const PALETTE: [u32; 12] = [
    0, WHITE, 0x80_8080, 0xE0_3030, 0xF0_8000, 0xF0_D000, 0x30_B030, 0x30_C0C0, 0x30_60E0, 0x80_30C0, 0xE0_40A0,
    0x8B_5A2B,
];
const PAPER: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pen,
    Line,
    Rectangle,
    Box,
    Oval,
    Fill,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Pen => "pen",
            Self::Line => "line",
            Self::Rectangle => "rect",
            Self::Box => "box",
            Self::Oval => "oval",
            Self::Fill => "fill",
        }
    }
}

fn stroke(art: &mut Surface, from: [i32; 2], to: [i32; 2], width: i32, color: u32) {
    let (across, down) = (to[0] - from[0], to[1] - from[1]);
    let steps = across.abs().max(down.abs()).max(1);
    for step in 0..=steps {
        art.disc([from[0] + across * step / steps, from[1] + down * step / steps], width, color);
    }
}

fn oval(art: &mut Surface, a: [i32; 2], b: [i32; 2], width: i32, color: u32) {
    let [left, top] = [a[0].min(b[0]), a[1].min(b[1])];
    let [right, bottom] = [a[0].max(b[0]), a[1].max(b[1])];
    let (half_width, half_height) = ((right - left) / 2, (bottom - top) / 2);
    let middle = [left + half_width, top + half_height];
    if half_width == 0 {
        return stroke(art, [middle[0], top], [middle[0], bottom], width, color);
    }
    if half_height == 0 {
        return stroke(art, [left, middle[1]], [right, middle[1]], width, color);
    }
    let mut draw = |x: i64, y: i64| {
        let (x, y) = (x as i32, y as i32);
        for (x, y) in [(x, y), (-x, y), (x, -y), (-x, -y)] {
            art.disc([middle[0] + x, middle[1] + y], width, color);
        }
    };
    let (wide, high) = (i64::from(half_width).pow(2), i64::from(half_height).pow(2));
    let (mut x, mut y) = (0, i64::from(half_height));
    let (mut slope_x, mut slope_y) = (0, 2 * wide * y);
    let mut error = high - wide * y + wide / 4;
    while slope_x < slope_y {
        draw(x, y);
        let goes_down = error >= 0;
        x += 1;
        slope_x += 2 * high;
        error += slope_x + high;
        if goes_down {
            y -= 1;
            slope_y -= 2 * wide;
            error -= slope_y;
        }
    }
    error = high * (2 * x + 1).pow(2) / 4 + wide * (y - 1).pow(2) - wide * high;
    while y >= 0 {
        draw(x, y);
        let goes_out = error <= 0;
        y -= 1;
        slope_y -= 2 * wide;
        error += wide - slope_y;
        if goes_out {
            x += 1;
            slope_x += 2 * high;
            error += slope_x;
        }
    }
}

#[derive(Default)]
struct History {
    undo: VecDeque<Vec<u32>>,
    redo: VecDeque<Vec<u32>>,
}

fn keep(pictures: &mut VecDeque<Vec<u32>>, art: &[u32]) {
    const MOST: usize = 8;
    if pictures.len() == MOST {
        pictures.pop_front();
    }
    pictures.push_back(art.into());
}

impl History {
    fn remember(&mut self, art: &[u32]) {
        keep(&mut self.undo, art);
        self.redo.clear();
    }

    fn go(&mut self, art: &mut [u32], is_undo: bool) {
        let (from, to) = if is_undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(picture) = from.pop_back() {
            keep(to, art);
            art.copy_from_slice(&picture);
        }
    }
}

fn save_png(art: &[u32]) -> bool {
    let rgb: Vec<u8> = art.iter().flat_map(|pixel| pixel.to_be_bytes().into_iter().skip(1)).collect();
    let mut file = vec![0; rgb.len() + rgb.len() / 2 + 1024];
    let mut matcher = codec::deflate::Matcher::new();
    let len = image::png::encode(&mut matcher, &rgb, ROW, &mut file);
    len.is_some_and(|len| files::write("PAINT.PNG", &file[..len]))
}

struct Painter {
    canvas: Canvas,
    history: History,
    color: usize,
    width: i32,
    tool: Tool,
    message: Option<&'static str>,
    last: Option<[i32; 2]>,
    anchor: [i32; 2],
    before: Vec<u32>,
}

impl Painter {
    fn art(&mut self) -> &mut [u32] {
        &mut self.canvas.pixels_mut()[ART_START..]
    }

    fn draw_toolbar(&mut self) {
        let (tool, width) = (self.tool.name(), self.width);
        let surface = &mut self.canvas.surface();
        surface.fill(Rect::new(0, 0, SIZE[0], TOOLBAR), 0x1A_1A24);
        for (index, (x, color)) in (3..).step_by(SWATCH as usize).zip(PALETTE).enumerate() {
            surface.fill(Rect::new(x, 3, SWATCH - 3, TOOLBAR - 6), color);
            if index == self.color {
                surface.fill(Rect::new(x - 1, 1, SWATCH - 1, 1), WHITE);
                surface.fill(Rect::new(x - 1, TOOLBAR - 2, SWATCH - 1, 1), WHITE);
                surface.fill(Rect::new(x - 1, 1, 1, TOOLBAR - 2), WHITE);
                surface.fill(Rect::new(x + SWATCH - 3, 1, 1, TOOLBAR - 2), WHITE);
            }
        }
        let left = 3 + PALETTE.len() as i32 * SWATCH + 8;
        if let Some(message) = self.message {
            return surface.write([left, 3], message, 0x46_E05A);
        }
        let help = "[ ]size  f l r b o g  u undo y redo  s bmp p png  Esc";
        surface.write([left, 3], format!("{tool}  br {width}  {help}"), 0xC8_D0F0);
    }

    fn press(&mut self, key: u8) -> bool {
        let had_message = self.message.is_some();
        if key != b's' {
            self.message = None;
        }
        match key {
            b'c' => {
                self.remember();
                self.art().fill(WHITE);
            }
            b'u' | b'y' => {
                let art = &mut self.canvas.pixels_mut()[ART_START..];
                self.history.go(art, key == b'u');
            }
            b'e' => self.color = PAPER,
            b'[' => self.width = (self.width - 1).max(1),
            b']' => self.width = (self.width + 1).min(WIDEST),
            b'f' => self.tool = Tool::Pen,
            b'l' => self.tool = Tool::Line,
            b'r' => self.tool = Tool::Rectangle,
            b'b' => self.tool = Tool::Box,
            b'o' => self.tool = Tool::Oval,
            b'g' => self.tool = Tool::Fill,
            b'1'..=b'9' => self.color = usize::from(key - b'1'),
            b'0' => self.color = 9,
            b's' => {
                let is_saved = files::save_picture("PAINT.BMP", self.art(), ROW);
                self.message = Some(if is_saved { "saved PAINT.BMP" } else { "save failed" });
            }
            b'p' => {
                let is_saved = save_png(self.art());
                self.message = Some(if is_saved { "saved PAINT.PNG" } else { "PNG save failed" });
            }
            _ => return had_message,
        }
        true
    }

    fn remember(&mut self) {
        self.history.remember(&self.canvas.pixels()[ART_START..]);
    }

    fn draw_shape(&mut self, at: [i32; 2]) {
        self.canvas.pixels_mut()[ART_START..].copy_from_slice(&self.before);
        let (from, width, color) = (self.anchor, self.width, PALETTE[self.color]);
        let art = &mut self.canvas.surface().clipped(ART);
        match self.tool {
            Tool::Line => stroke(art, from, at, width, color),
            Tool::Rectangle => {
                let corners = [from, [at[0], from[1]], at, [from[0], at[1]], from];
                corners.windows(2).for_each(|side| stroke(art, side[0], side[1], width, color));
            }
            Tool::Box => {
                let first = [from[0].min(at[0]), from[1].min(at[1])];
                let last = [from[0].max(at[0]) + 1, from[1].max(at[1]) + 1];
                art.fill(Rect::between(first, last), color);
            }
            Tool::Oval => oval(art, from, at, width, color),
            Tool::Pen | Tool::Fill => {}
        }
    }

    fn draw_to(&mut self, at: [i32; 2]) -> bool {
        let last = self.last.replace(at);
        if last.is_none() {
            self.remember();
            if !matches!(self.tool, Tool::Pen | Tool::Fill) {
                self.anchor = at;
                self.before.copy_from_slice(&self.canvas.pixels()[ART_START..]);
            }
        }
        let color = PALETTE[self.color];
        match self.tool {
            Tool::Pen => stroke(&mut self.canvas.surface().clipped(ART), last.unwrap_or(at), at, self.width, color),
            Tool::Fill if last.is_none() => {
                flood(self.art(), ROW, ((at[1] - TOOLBAR) * SIZE[0] + at[0]) as usize, color);
            }
            Tool::Fill => return false,
            _ if last == Some(at) => return false,
            _ => self.draw_shape(at),
        }
        true
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    canvas.pixels_mut().fill(WHITE);
    let mut painter = Painter {
        canvas,
        history: History::default(),
        color: 0,
        width: 3,
        tool: Tool::Pen,
        message: None,
        last: None,
        anchor: [0; 2],
        before: vec![0; ROW * SIZE[1] as usize - ART_START],
    };
    painter.draw_toolbar();
    painter.canvas.show();
    loop {
        let key = poll_key();
        if key == Some(ESCAPE) {
            return Ok(());
        }
        let mut is_changed = key.is_some_and(|key| painter.press(key));
        if is_changed {
            painter.draw_toolbar();
        }
        let Mouse { x, y, is_left_down, .. } = mouse();
        let is_down = is_left_down && x >= 0;
        if is_down && y >= TOOLBAR {
            is_changed |= painter.draw_to([x, y]);
        } else {
            let color = usize::try_from((x - 3) / SWATCH).ok().filter(|&color| color < PALETTE.len());
            if let Some(color) = color.filter(|&color| is_down && painter.last.is_none() && color != painter.color) {
                painter.color = color;
                painter.draw_toolbar();
                is_changed = true;
            }
            painter.last = None;
        }
        if is_changed {
            painter.canvas.show();
        }
        sleep_ms(8);
    }
}

ulib::main!(run);
