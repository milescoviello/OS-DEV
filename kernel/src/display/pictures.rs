use alloc::vec::Vec;
use core::fmt;

use image::bmp;

use super::{PIXEL, SHOWN, display, size};
use crate::files::system::window::Window;
use crate::lock::TaskLock;
use crate::{compress, files, task};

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

fn take_picture() -> Option<Vec<u32>> {
    const TRIES: usize = 20;
    let [width, height] = size();
    let mut picture = Vec::new();
    picture.try_reserve_exact(width * height).ok()?;
    // The desktop takes the picture away while it changes it.
    for _ in 0..TRIES {
        picture.extend_from_slice(&SHOWN.lock());
        if !picture.is_empty() {
            return Some(picture);
        }
        task::sleep_ms(1);
    }
    let display = display()?;
    let ([width, height], pixel) = display.sample([width, height]);
    picture.extend((0..height).flat_map(|y| (0..width).map(move |x| [x, y])).map(|[x, y]| pixel(x, y)));
    Some(picture)
}

/// A program reads this in many pieces, and all of them have to be from the same picture.
pub fn print_screen(out: &mut Window) -> fmt::Result {
    static PICTURE: TaskLock<Vec<u32>> = TaskLock::new(Vec::new());
    let mut picture = PICTURE.lock();
    if out.is_at_start() {
        *picture = take_picture().ok_or(fmt::Error)?;
    }
    if picture.is_empty() {
        return Ok(());
    }
    out.add(&bmp::headers_before_pixels_from_the_top(size()).ok_or(fmt::Error)?)?;
    // SAFETY: these are the bytes of the pixels, and any byte is a valid `u8`.
    out.add(unsafe { core::slice::from_raw_parts(picture.as_ptr().cast(), picture.len() * PIXEL) })?;
    *picture = Vec::new();
    Ok(())
}
