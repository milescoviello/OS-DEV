use draw::Surface;

use crate::paint::{Area, Paint, color};

pub const SIZE: i32 = 14;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Folder,
    Bars,
    Information,
    Program,
}

enum Kind {
    Text,
    Picture,
    Code,
    Archive,
    Sound,
    Program,
    Game,
}

pub fn ending(name: &[u8]) -> Option<&[u8]> {
    name.iter().rposition(|&byte| byte == b'.').map(|dot| &name[dot + 1..])
}

fn kind(name: &[u8]) -> Kind {
    match ending(name) {
        Some(b"SVG" | b"PNG" | b"BMP" | b"GIF" | b"JPG" | b"JPE") => Kind::Picture,
        Some(b"C" | b"H" | b"JS") => Kind::Code,
        Some(b"GZ" | b"TAR" | b"TGZ" | b"ZIP") => Kind::Archive,
        Some(b"WAV") => Kind::Sound,
        Some(b"ELF" | b"SH") => Kind::Program,
        Some(b"NES" | b"GB") => Kind::Game,
        _ => Kind::Text,
    }
}

pub fn file_color(name: &[u8]) -> u32 {
    match kind(name) {
        Kind::Text => color::DIM_TEXT,
        Kind::Picture => color::VIOLET,
        Kind::Code => color::AMBER,
        Kind::Archive => color::RED,
        Kind::Sound => color::CYAN,
        Kind::Program => color::GREEN,
        Kind::Game => color::MAGENTA,
    }
}

pub fn draw(surface: &mut Surface, icon: Icon, x: i32, y: i32) {
    let (middle, center) = (x + 7, y + 7);
    match icon {
        Icon::Folder => {
            surface.bar(x + 1, y + 3, 6, 2, color::DARK_AMBER);
            surface.bar(x + 1, y + 4, 12, 8, color::AMBER);
            surface.bar(x + 1, y + 4, 12, 1, color::TEXT);
        }
        Icon::Bars => {
            surface.bar(x + 2, y + 8, 2, 4, color::GREEN);
            surface.bar(x + 6, y + 5, 2, 7, color::AMBER);
            surface.bar(x + 10, y + 3, 2, 9, color::CYAN);
        }
        Icon::Information => {
            surface.disc([middle, center], 6, color::TEXT);
            surface.bar(middle, y + 3, 1, 2, color::MAGENTA);
            surface.bar(middle, y + 6, 1, 5, color::MAGENTA);
        }
        Icon::Program => {
            for down in -5..=5_i32 {
                let half = 6 - down.abs();
                surface.bar(middle - half, center + down, half * 2, 1, color::DIM_TEXT);
            }
            surface.bar(middle - 1, center - 1, 2, 2, color::MAGENTA);
        }
    }
}

pub fn draw_file(surface: &mut Surface, name: &[u8], x: i32, y: i32) {
    let color = file_color(name);
    match kind(name) {
        Kind::Text => {
            let dark = color >> 1 & 0x7F7F7F;
            surface.bar(x + 3, y + 1, 8, 12, color);
            surface.bar(x + 4, y + 4, 6, 1, dark);
            surface.bar(x + 4, y + 7, 6, 1, dark);
            surface.bar(x + 4, y + 10, 4, 1, dark);
        }
        Kind::Picture => {
            surface.outline(Area::new(x + 1, y + 2, 12, 10), 1, color);
            for row in 0..4 {
                surface.bar(x + 7 - row, y + 8 + row, 1 + 2 * row, 1, color);
            }
            surface.disc([x + 10, y + 5], 1, color);
        }
        Kind::Code => {
            for (inward, row) in [0, 1, 2, 1, 0].into_iter().zip(0..) {
                surface.bar(x + 4 - inward, y + 4 + row, 2, 1, color);
                surface.bar(x + 8 + inward, y + 4 + row, 2, 1, color);
            }
        }
        Kind::Archive => {
            surface.outline(Area::new(x + 2, y + 2, 10, 10), 1, color);
            surface.bar(x + 2, y + 6, 10, 1, color);
            surface.bar(x + 6, y + 2, 1, 4, color);
        }
        Kind::Sound => {
            surface.disc([x + 4, y + 10], 2, color);
            surface.bar(x + 5, y + 3, 1, 7, color);
            surface.bar(x + 6, y + 3, 2, 3, color);
        }
        Kind::Program => {
            for (width, row) in [1, 2, 3, 4, 4, 3, 2, 1].into_iter().zip(0..) {
                surface.bar(x + 4, y + 3 + row, width, 1, color);
            }
        }
        Kind::Game => {
            surface.bar(x + 2, y + 4, 10, 8, color);
            surface.bar(x + 5, y + 2, 4, 2, color);
        }
    }
}
