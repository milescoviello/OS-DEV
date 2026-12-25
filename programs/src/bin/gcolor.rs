#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, GREEN, LABEL};
use ulib::keys::{DOWN, ESCAPE, LEFT, Mouse, RIGHT, UP, mouse};
use ulib::{Canvas, canvas, clipboard, files, poll_key, sleep_ms};

const SIZE: [i32; 2] = [300, 300];
const SLIDER_X: i32 = 44;
const SLIDER_WIDTH: i32 = 226;
const SLIDERS: [(i32, &str); 3] = [(130, "R"), (172, "G"), (214, "B")];
const SAVED_X: i32 = 14;
const SAVED_Y: i32 = 246;
const SAVED_STEP: i32 = 32;
const MOST_SAVED: usize = 8;
const FILE: &str = "PALETTE.DAT";

type Rgb = [u8; 3];

fn hex([red, green, blue]: Rgb) -> String {
    format!("{red:02X}{green:02X}{blue:02X}")
}

fn pixel([red, green, blue]: Rgb) -> u32 {
    u32::from_be_bytes([0, red, green, blue])
}

fn load() -> Vec<Rgb> {
    let mut room = [0; 127];
    let text = files::read(FILE, &mut room).unwrap_or_default();
    let digit = |byte: u8| char::from(byte).to_digit(16).unwrap_or(0) as u8;
    let colors = text.split(|&byte| byte == b'\n').filter_map(|line| {
        let digits = line.trim_ascii_start().first_chunk::<6>()?.map(digit);
        Some([0, 2, 4].map(|index| digits[index] * 16 + digits[index + 1]))
    });
    colors.take(MOST_SAVED).collect()
}

fn save(colors: &[Rgb]) {
    let text: String = colors.iter().map(|&color| hex(color) + "\n").collect();
    files::write(FILE, text.as_bytes());
}

fn draw_slider(surface: &mut Surface, channel: usize, value: u8, is_active: bool) {
    let (y, name) = SLIDERS[channel];
    surface.write([18, y + 2], name, if is_active { GREEN } else { DIM });
    for x in 0..SLIDER_WIDTH {
        let mut color = [0; 3];
        color[channel] = (x * 255 / SLIDER_WIDTH) as u8;
        surface.fill(Rect::new(SLIDER_X + x, y, 1, 14), pixel(color));
    }
    surface.sunken([SLIDER_X - 1, y - 1, SLIDER_WIDTH + 2, 16]);
    let handle = SLIDER_X + i32::from(value) * SLIDER_WIDTH / 255;
    surface.fill(Rect::new(handle - 2, y - 4, 5, 22), 0xFF_FFFF);
    surface.fill(Rect::new(handle - 1, y - 3, 3, 20), 0x30_3840);
    surface.write([SLIDER_X + SLIDER_WIDTH + 8, y + 2], format!("{value}"), LABEL);
}

fn draw(surface: &mut Surface, color: Rgb, active: usize, saved: &[Rgb]) {
    surface.faceplate(SIZE);
    surface.fill(Rect::new(13, 13, SIZE[0] - 26, 72), pixel(color));
    surface.sunken([12, 12, SIZE[0] - 24, 74]);
    surface.write_glowing([14, 96], format!("#{}", hex(color)), 2, [AMBER, DARK_AMBER]);
    let [red, green, blue] = color;
    surface.write([150, 100], format!("rgb({red}, {green}, {blue})"), DIM);
    for (channel, &value) in color.iter().enumerate() {
        draw_slider(surface, channel, value, channel == active);
    }
    surface.write([14, 232], "SAVED", DIM);
    for (x, &color) in (SAVED_X..).step_by(SAVED_STEP as usize).zip(saved) {
        surface.fill(Rect::new(x, SAVED_Y, 28, 26), pixel(color));
        surface.raised([x, SAVED_Y, 28, 26]);
    }
    surface.write([14, SIZE[1] - 16], "r/g/b a/d   s save  c copy  q quit", DIM);
}

fn run() -> Result<(), canvas::Error> {
    const STEP: u8 = 8;
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut color: Rgb = [32, 178, 170];
    let mut active = 0;
    let mut saved = load();
    let mut shown = None;
    loop {
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b'r') => active = 0,
            Some(b'g') => active = 1,
            Some(b'b') => active = 2,
            Some(b'a' | LEFT) => color[active] = color[active].saturating_sub(STEP),
            Some(b'd' | RIGHT) => color[active] = color[active].saturating_add(STEP),
            Some(UP) => active = (active + 2) % 3,
            Some(DOWN) => active = (active + 1) % 3,
            Some(b'c' | b'C') => _ = clipboard::copy(format!("#{}", hex(color)).as_bytes()),
            Some(b's' | b'S') => {
                if saved.len() == MOST_SAVED {
                    saved.remove(0);
                }
                saved.push(color);
                save(&saved);
                shown = None;
            }
            _ => {}
        }
        let Mouse { x, y, is_left_down, .. } = mouse();
        if is_left_down && x >= 0 {
            let is_beside = (SLIDER_X - 6..=SLIDER_X + SLIDER_WIDTH + 6).contains(&x);
            for (channel, (slider_y, _)) in SLIDERS.into_iter().enumerate() {
                if is_beside && (slider_y - 12..=slider_y + 18).contains(&y) {
                    color[channel] = ((x - SLIDER_X) * 255 / SLIDER_WIDTH).clamp(0, 255) as u8;
                    active = channel;
                }
            }
            if x >= SAVED_X && (SAVED_Y..SAVED_Y + 26).contains(&y) {
                color = *saved.get(((x - SAVED_X) / SAVED_STEP) as usize).unwrap_or(&color);
            }
        }
        if shown != Some((color, active)) {
            shown = Some((color, active));
            draw(&mut canvas.surface(), color, active, &saved);
            canvas.show();
        }
        sleep_ms(40);
    }
}

ulib::main!(run);
