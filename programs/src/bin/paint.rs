#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::painting::flood;
use ulib::keys::{ESCAPE, Mouse, mouse};
use ulib::{Canvas, canvas, files, poll_key, sleep_ms};

const SIZE: [i32; 2] = [300, 200];
const BACKGROUND: u32 = 0x10_1018;
const GREEN: u32 = 0x40_E060;
const RED: u32 = 0xFF_4040;
const BLUE: u32 = 0x40_90FF;
const WHITE: u32 = 0xFF_FFFF;
const PALETTE: [u32; 8] = [0xF0_F0F0, RED, GREEN, BLUE, 0xFF_D040, 0xFF_60D0, 0x40_E0E0, BACKGROUND];
const FILE: &str = "PAINT.BMP";
const NOTICE_FRAMES: u32 = 40;
const WIDEST: i32 = 20;

#[derive(Clone, Copy)]
enum Tool {
    Brush,
    Line,
    Rectangle,
    Circle,
}

fn stroke(surface: &mut Surface, [mut x, mut y]: [i32; 2], to: [i32; 2], width: i32, color: u32) {
    let (across, down) = ((to[0] - x).abs(), (to[1] - y).abs());
    let mut error = across - down;
    loop {
        surface.disc([x, y], width, color);
        if [x, y] == to {
            return;
        }
        let before = 2 * error;
        if before >= -down {
            error -= down;
            x += if x < to[0] { 1 } else { -1 };
        }
        if before <= across {
            error += across;
            y += if y < to[1] { 1 } else { -1 };
        }
    }
}

fn circle(surface: &mut Surface, [x, y]: [i32; 2], radius: i32, width: i32, color: u32) {
    let (mut long, mut short, mut error) = (radius, 0, 0);
    while long >= short {
        for (across, down) in [(long, short), (short, long)] {
            for (across, down) in [(across, down), (-across, down), (across, -down), (-across, -down)] {
                surface.disc([x + across, y + down], width, color);
            }
        }
        short += 1;
        if error <= 0 {
            error += 2 * short + 1;
        }
        if error > 0 {
            long -= 1;
            error -= 2 * long + 1;
        }
    }
}

fn draw_palette(surface: &mut Surface, chosen: usize) {
    for (index, (x, color)) in (3..).step_by(16).zip(PALETTE).enumerate() {
        surface.fill(Rect::new(x, 3, 14, 12), color);
        if index == chosen {
            surface.fill(Rect::new(x - 1, 2, 16, 1), WHITE);
            surface.fill(Rect::new(x - 1, 15, 16, 1), WHITE);
        }
    }
}

fn load(canvas: &mut Canvas) -> bool {
    const MOST_BYTES: usize = 54 + (SIZE[0] * SIZE[1] * 4 + SIZE[1] * 4) as usize + 64;
    let Some(picture) = files::read_start(FILE, MOST_BYTES).and_then(|file| image::bmp::decode(&file)) else {
        return false;
    };
    let rows = picture.rgba.as_chunks::<4>().0.chunks_exact(picture.width);
    for (to, from) in canvas.rows_mut().zip(rows) {
        for (to, &[red, green, blue, _]) in to.iter_mut().zip(from) {
            *to = u32::from_be_bytes([0, red, green, blue]);
        }
    }
    true
}

struct Painter {
    canvas: Canvas,
    color: usize,
    width: i32,
    tool: Tool,
    last: Option<[i32; 2]>,
    anchor: Option<([i32; 2], Vec<u32>)>,
}

impl Painter {
    fn press(&mut self, key: u8) -> Option<(u32, u32)> {
        match key {
            b'1'..=b'8' => self.color = usize::from(key - b'1'),
            b'c' => self.canvas.pixels_mut().fill(BACKGROUND),
            b'+' | b'=' => self.width = (self.width + 1).min(WIDEST),
            b'-' | b'_' => self.width = (self.width - 1).max(1),
            b'g' => {
                let Mouse { x, y, .. } = mouse();
                if (0..SIZE[0]).contains(&x) && (0..SIZE[1]).contains(&y) {
                    let start = (y * SIZE[0] + x) as usize;
                    flood(self.canvas.pixels_mut(), SIZE[0] as usize, start, PALETTE[self.color]);
                }
            }
            b'b' => self.tool = Tool::Brush,
            b'l' => self.tool = Tool::Line,
            b'r' => self.tool = Tool::Rectangle,
            b'o' => self.tool = Tool::Circle,
            b's' => {
                let is_saved = files::save_picture(FILE, self.canvas.pixels(), SIZE[0] as usize);
                return Some((NOTICE_FRAMES, if is_saved { GREEN } else { RED }));
            }
            b'L' => return Some((NOTICE_FRAMES, if load(&mut self.canvas) { BLUE } else { RED })),
            _ => {}
        }
        None
    }

    fn brush_to(&mut self, at: [i32; 2], width: i32, color: u32) {
        stroke(&mut self.canvas.surface(), self.last.unwrap_or(at), at, width, color);
        self.last = Some(at);
    }

    fn drag_to(&mut self, at: [i32; 2]) {
        let (width, color) = (self.width, PALETTE[self.color]);
        let (from, before) = self.anchor.get_or_insert_with(|| (at, self.canvas.pixels().into()));
        self.canvas.pixels_mut().copy_from_slice(before);
        let surface = &mut self.canvas.surface();
        match self.tool {
            Tool::Circle => {
                let radius = ((at[0] - from[0]).pow(2) + (at[1] - from[1]).pow(2)).isqrt();
                circle(surface, *from, radius, width, color);
            }
            Tool::Rectangle => {
                let [other, opposite] = [[at[0], from[1]], [from[0], at[1]]];
                for (from, to) in [(*from, other), (opposite, at), (*from, opposite), (other, at)] {
                    stroke(surface, from, to, width, color);
                }
            }
            Tool::Line | Tool::Brush => stroke(surface, *from, at, width, color),
        }
    }

    fn follow(&mut self, Mouse { x, y, is_left_down, is_right_down, .. }: Mouse) {
        const EXTRA_WIDTH_OF_RUBBER: i32 = 2;
        let is_inside = x >= 0 && y >= 0;
        if is_inside && is_left_down {
            match self.tool {
                Tool::Brush => self.brush_to([x, y], self.width, PALETTE[self.color]),
                _ => self.drag_to([x, y]),
            }
        } else if is_inside && is_right_down {
            self.brush_to([x, y], self.width + EXTRA_WIDTH_OF_RUBBER, BACKGROUND);
        } else {
            (self.last, self.anchor) = (None, None);
        }
    }

    fn show_with_notice(&mut self, color: u32) {
        const SIDE: i32 = 8;
        let left = SIZE[0] - 9;
        let places = || (0..SIDE * SIDE).map(|index| (left + index % SIDE, index / SIDE));
        let surface = &mut self.canvas.surface();
        let before: Vec<u32> = places().filter_map(|(x, y)| surface.pixel(x, y)).collect();
        surface.fill(Rect::new(left, 0, SIDE, SIDE), color);
        self.canvas.show();
        let surface = &mut self.canvas.surface();
        places().zip(before).for_each(|((x, y), color)| surface.set_pixel(x, y, color));
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    canvas.pixels_mut().fill(BACKGROUND);
    let mut painter = Painter { canvas, color: 1, width: 2, tool: Tool::Brush, last: None, anchor: None };
    let mut notice = (0, 0);
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(key) => notice = painter.press(key).unwrap_or(notice),
            None => {}
        }
        painter.follow(mouse());
        draw_palette(&mut painter.canvas.surface(), painter.color);
        if notice.0 > 0 {
            painter.show_with_notice(notice.1);
            notice.0 -= 1;
        } else {
            painter.canvas.show();
        }
        sleep_ms(12);
    }
}

ulib::main!(run);
