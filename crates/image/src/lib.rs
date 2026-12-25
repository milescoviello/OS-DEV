#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bmp;
pub mod gif;
mod jpeg;
pub mod png;
pub mod svg;
mod webp;

use alloc::vec::Vec;

const MAX_SIDE: usize = 2048;
const MAX_PIXELS: usize = 1 << 20;

pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl Image {
    fn new(width: usize, height: usize) -> Option<Self> {
        fits(width, height).then_some(())?;
        Some(Self { width, height, rgba: zeroed(width * height * 4)? })
    }

    fn rows(&mut self) -> impl Iterator<Item = &mut [[u8; 4]]> {
        self.rgba.as_chunks_mut().0.chunks_exact_mut(self.width)
    }
}

fn fits(width: usize, height: usize) -> bool {
    (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height) && width * height <= MAX_PIXELS
}

fn zeroed<T: Copy + Default>(len: usize) -> Option<Vec<T>> {
    let mut items = Vec::new();
    items.try_reserve_exact(len).ok()?;
    items.resize(len, T::default());
    Some(items)
}

pub fn decode(data: &[u8]) -> Option<Image> {
    match data {
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => webp::decode(data),
        [0xFF, 0xD8, 0xFF, ..] => jpeg::decode(data),
        [b'B', b'M', ..] => bmp::decode(data),
        [0x89, b'P', b'N', b'G', ..] => png::decode(data),
        [b'G', b'I', b'F', b'8', ..] => gif::decode(data),
        _ if svg::looks_like_svg(data) => svg::decode(data),
        _ => None,
    }
}
