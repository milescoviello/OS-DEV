#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use image::Image;
use programs::faceplate::Faceplate;
use ulib::keys::{Clicks, DOWN, ESCAPE, LEFT, RIGHT, UP};
use ulib::{Canvas, canvas, files, poll_key, process, program, sleep_ms};

const SIZE: [i32; 2] = [480, 384];
const PICTURE_HEIGHT: i32 = 360;
const BACKGROUND: u32 = 0x14_181E;
const MOST_ZOOM: usize = 8;
const ENDINGS: [&[u8]; 8] = [b".png", b".gif", b".jpg", b".jpeg", b".bmp", b".svg", b".webp", b".web"];

fn find_pictures() -> Vec<Vec<u8>> {
    const MOST_BYTES: usize = 16_384;
    const LONGEST_NAME: usize = 23;
    const MOST_PICTURES: usize = 64;
    let list = files::list(MOST_BYTES);
    let names = list.split(|&byte| byte == b'\n').filter_map(|line| line.split(|&byte| byte == b' ').next());
    let names = names.map(|name| &name[..name.len().min(LONGEST_NAME)]);
    let is_picture = |name: &&[u8]| ENDINGS.iter().any(|end| name.to_ascii_lowercase().ends_with(end));
    names.filter(is_picture).take(MOST_PICTURES).map(Vec::from).collect()
}

fn load(name: &[u8]) -> Option<Image> {
    const MOST_BYTES: usize = 512 << 10;
    image::decode(&files::read_start(name, MOST_BYTES)?)
}

fn pixels(picture: &Image) -> impl Iterator<Item = u32> {
    picture.rgba.as_chunks::<4>().0.iter().map(|&[red, green, blue, _]| u32::from_be_bytes([0, red, green, blue]))
}

struct Viewer {
    names: Vec<Vec<u8>>,
    current: usize,
    loaded: Option<usize>,
    picture: Option<Image>,
    zoom: usize,
    corner: [usize; 2],
}

impl Viewer {
    fn load_current(&mut self) -> bool {
        if self.names.is_empty() || self.loaded == Some(self.current) {
            return false;
        }
        self.loaded = Some(self.current);
        self.picture = load(&self.names[self.current]);
        self.zoom = 1;
        self.corner = [0; 2];
        true
    }

    fn step(&mut self, goes_on: bool) {
        let count = self.names.len();
        self.current = (self.current + if goes_on { 1 } else { count - 1 }) % count;
    }

    fn size(&self) -> [usize; 2] {
        self.picture.as_ref().map_or([0; 2], |picture| [picture.width, picture.height])
    }

    fn visible(&self) -> [usize; 2] {
        self.size().map(|size| (size / self.zoom).max(1))
    }

    fn move_corner(&mut self, corner: [usize; 2]) {
        let (size, visible) = (self.size(), self.visible());
        self.corner = [0, 1].map(|axis| corner[axis].min(size[axis].saturating_sub(visible[axis])));
    }

    fn pan(&mut self, key: u8) {
        const STEPS: usize = 6;
        let [across, down] = self.size().map(|size| (size / (self.zoom * STEPS)).max(1));
        let [x, y] = self.corner;
        self.move_corner(match key {
            UP => [x, y.saturating_sub(down)],
            DOWN => [x, y + down],
            LEFT => [x.saturating_sub(across), y],
            _ => [x + across, y],
        });
    }

    fn zoom_in(&mut self) {
        let size = self.size();
        let middle = [0, 1].map(|axis| self.corner[axis] + (size[axis] / self.zoom - size[axis] / (self.zoom * 2)) / 2);
        self.zoom *= 2;
        self.move_corner(middle);
    }

    fn zoom_out(&mut self) {
        self.zoom /= 2;
        self.move_corner(self.corner);
    }

    fn draw_picture(&self, canvas: &mut Canvas, picture: &Image) {
        let [width, height] = [SIZE[0] as usize, PICTURE_HEIGHT as usize];
        let shown = if picture.height * width / picture.width > height {
            [picture.width * height / picture.height, height]
        } else {
            [width, picture.height * width / picture.width]
        };
        let [shown_width, shown_height] = shown.map(|size| size.max(1));
        let [left, top] = [(width - shown_width) / 2, (height - shown_height) / 2];
        let visible = self.visible();
        let source = picture.rgba.as_chunks::<4>().0;
        for (y, row) in canvas.rows_mut().skip(top).take(shown_height).enumerate() {
            let source_y = (self.corner[1] + y * visible[1] / shown_height).min(picture.height - 1);
            for (x, pixel) in row[left..left + shown_width].iter_mut().enumerate() {
                let source_x = (self.corner[0] + x * visible[0] / shown_width).min(picture.width - 1);
                let [red, green, blue, _] = source[source_y * picture.width + source_x];
                *pixel = u32::from_be_bytes([0, red, green, blue]);
            }
        }
    }

    fn draw(&self, canvas: &mut Canvas) {
        let surface = &mut canvas.surface();
        surface.fill(Rect::EVERYTHING, BACKGROUND);
        if self.names.is_empty() {
            surface.write([20, 32], "No image files on disk.", 0xE0_A0A0);
            return surface.write([20, 56], "(expected TEST.PNG, PHOTO.JPG, LOGO.GIF, ...)", 0x80_8890);
        }
        if let Some(picture) = &self.picture {
            self.draw_picture(canvas, picture);
        } else {
            surface.fill(Rect::new(0, 0, SIZE[0], PICTURE_HEIGHT), 0x28_1418);
            surface.write([20, 32], "decode failed", 0xF0_8080);
        }
        let [width, height] = self.size();
        let name = &self.names[self.current];
        let mut caption = name[..name.len().min(20)].to_vec();
        caption.extend(format!("  {width}x{height} [{}/{}]", self.current + 1, self.names.len()).bytes());
        if self.zoom > 1 {
            caption.extend(format!(" {}x", self.zoom).bytes());
        }
        let surface = &mut canvas.surface();
        draw_bar(surface, &caption, 0xC8_D0DE);
        surface.write([SIZE[0] - 21 * 8 - 6, PICTURE_HEIGHT + 5], "n/p +/-:zoom s:save q", 0x70_7888);
    }

    fn save(&self, canvas: &mut Canvas) {
        let Some(picture) = &self.picture else { return };
        let pixels: Vec<u32> = pixels(picture).collect();
        let is_saved = files::save_picture("VIEW.BMP", &pixels, picture.width);
        let (text, color) =
            if is_saved { ("saved VIEW.BMP (native size)", 0x50_E0A0) } else { ("save failed", 0xF0_8080) };
        draw_bar(&mut canvas.surface(), text.as_bytes(), color);
        canvas.show();
    }

    fn press(&mut self, key: u8, canvas: &mut Canvas) -> bool {
        match key {
            _ if self.names.is_empty() => return false,
            UP | DOWN | LEFT | RIGHT if self.zoom > 1 => self.pan(key),
            b'n' | b' ' | RIGHT => self.step(true),
            b'p' | LEFT => self.step(false),
            b'+' | b'=' if self.picture.is_some() && self.zoom < MOST_ZOOM => self.zoom_in(),
            b'-' | b'_' if self.zoom > 1 => self.zoom_out(),
            b'w' => {
                process::set_wallpaper(&self.names[self.current]);
                return false;
            }
            b's' => {
                self.save(canvas);
                return false;
            }
            _ => return false,
        }
        true
    }
}

fn draw_bar(surface: &mut Surface, text: &[u8], color: u32) {
    surface.fill(Rect::new(0, PICTURE_HEIGHT, SIZE[0], SIZE[1] - PICTURE_HEIGHT), 0x10_1418);
    surface.fill(Rect::new(0, PICTURE_HEIGHT, SIZE[0], 1), 0x2A_3340);
    surface.write([8, PICTURE_HEIGHT + 5], text, color);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut viewer =
        Viewer { names: find_pictures(), current: 0, loaded: None, picture: None, zoom: 1, corner: [0; 2] };
    let mut room = [0; 23];
    let wanted = program::argument(&mut room);
    viewer.current = viewer.names.iter().position(|name| name.eq_ignore_ascii_case(wanted)).unwrap_or(0);
    let mut clicks = Clicks::default();
    let mut is_changed = true;
    loop {
        if viewer.load_current() || is_changed {
            viewer.draw(&mut canvas);
            canvas.show();
        }
        let key = poll_key();
        if matches!(key, Some(b'q' | ESCAPE)) {
            return Ok(());
        }
        is_changed = key.is_some_and(|key| viewer.press(key, &mut canvas));
        if let Some([x, _]) = clicks.poll().filter(|_| viewer.zoom == 1 && !viewer.names.is_empty()) {
            viewer.step(x >= SIZE[0] / 2);
            is_changed = true;
        }
        sleep_ms(70);
    }
}

ulib::main!(run);
