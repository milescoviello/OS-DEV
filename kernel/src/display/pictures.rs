use alloc::vec::Vec;

use image::bmp;

use super::display;
use crate::{compress, files};

const LARGEST_SCREENSHOT: [usize; 2] = [512, 384];

fn png([width, height]: [usize; 2], pixel: impl Fn(usize, usize) -> u32) -> Option<Vec<u8>> {
    let mut rgb = Vec::new();
    rgb.try_reserve_exact(width * height * 3).ok()?;
    for y in 0..height {
        rgb.extend((0..width).flat_map(|x| pixel(x, y).to_be_bytes().into_iter().skip(1)));
    }
    let raw = (width * 3 + 1) * height;
    let mut out = Vec::new();
    let room = raw + raw / 2 + 1024;
    out.try_reserve_exact(room).ok()?;
    out.resize(room, 0);
    let len = compress::png(&rgb, width, &mut out)?;
    out.truncate(len);
    Some(out)
}

pub fn save_screen(path: &[u8], is_png: bool) -> Option<()> {
    let display = display()?;
    let (size, pixel) = display.sample(LARGEST_SCREENSHOT);
    let data = if is_png { png(size, pixel)? } else { bmp::encode(size, pixel)? };
    files::write(path, &data).ok().map(|_| ())
}

pub fn save_picture(path: &[u8], size: [usize; 2], pixel: impl Fn(usize, usize) -> u32) -> Option<()> {
    files::write(path, &bmp::encode(size, pixel)?).ok().map(|_| ())
}
