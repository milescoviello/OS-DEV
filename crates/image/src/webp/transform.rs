use alloc::vec::Vec;

use super::bits::Bits;
use super::pixels;
use crate::zeroed;

const BLACK: u32 = 0xFF00_0000;

pub enum Transform {
    Predict { modes: Vec<u32>, block_bits: u32 },
    Colour { factors: Vec<u32>, block_bits: u32 },
    AddGreen,
    Palette { colours: Vec<u32>, pack_bits: u32 },
}

fn add(a: u32, b: u32) -> u32 {
    let (a, b) = (a.to_le_bytes(), b.to_le_bytes());
    u32::from_le_bytes(core::array::from_fn(|i| a[i].wrapping_add(b[i])))
}

fn average(a: u32, b: u32) -> u32 {
    let (a, b) = (a.to_le_bytes(), b.to_le_bytes());
    u32::from_le_bytes(core::array::from_fn(|i| a[i].midpoint(b[i])))
}

fn combine(a: u32, b: u32, c: u32, channel: fn(i32, i32, i32) -> i32) -> u32 {
    let [a, b, c] = [a, b, c].map(u32::to_le_bytes);
    u32::from_le_bytes(core::array::from_fn(|i| {
        channel(i32::from(a[i]), i32::from(b[i]), i32::from(c[i])).clamp(0, 255) as u8
    }))
}

fn select(left: u32, above: u32, corner: u32) -> u32 {
    let distance = |a: u32, b: u32| -> i32 {
        a.to_le_bytes().iter().zip(b.to_le_bytes()).map(|(&a, b)| i32::from(a.abs_diff(b))).sum()
    };
    if distance(left, corner) <= distance(above, corner) { above } else { left }
}

fn predict(mode: u8, left: u32, above: u32, right: u32, corner: u32) -> u32 {
    match mode & 15 {
        0 => BLACK,
        2 => above,
        3 => right,
        4 => corner,
        5 => average(average(left, right), above),
        6 => average(left, corner),
        7 => average(left, above),
        8 => average(corner, above),
        9 => average(above, right),
        10 => average(average(left, corner), average(above, right)),
        11 => select(left, above, corner),
        12 => combine(left, above, corner, |left, above, corner| left + above - corner),
        13 => combine(average(left, above), corner, 0, |middle, corner, _| middle + (middle - corner) / 2),
        _ => left,
    }
}

fn delta(factor: u8, channel: u8) -> u8 {
    ((i32::from(factor.cast_signed()) * i32::from(channel.cast_signed())) >> 5) as u8
}

impl Transform {
    pub fn read(bits: &mut Bits, width: usize, height: usize) -> Option<Self> {
        let kind = bits.number(2)?;
        match kind {
            0 | 1 => {
                let block_bits = bits.number(3)? + 2;
                let blocks = [width, height].map(|side| side.div_ceil(1 << block_bits));
                let data = pixels(bits, blocks[0], blocks[1], true)?;
                Some(match kind {
                    0 => Self::Predict { modes: data, block_bits },
                    _ => Self::Colour { factors: data, block_bits },
                })
            }
            2 => Some(Self::AddGreen),
            _ => {
                let count = bits.number(8)? as usize + 1;
                let mut colours = pixels(bits, count, 1, true)?;
                for i in 1..count {
                    colours[i] = add(colours[i], colours[i - 1]);
                }
                let pack_bits = match count {
                    ..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                Some(Self::Palette { colours, pack_bits })
            }
        }
    }

    pub fn kind(&self) -> core::mem::Discriminant<Self> {
        core::mem::discriminant(self)
    }

    pub fn is_by_block(&self) -> bool {
        matches!(self, Self::Predict { .. } | Self::Colour { .. })
    }

    pub fn packed_width(&self, width: usize) -> Option<usize> {
        match self {
            Self::Palette { pack_bits: bits @ 1.., .. } => Some(width.div_ceil(1 << bits)),
            _ => None,
        }
    }

    pub fn undo(&self, mut pixels: Vec<u32>, width: usize, height: usize) -> Option<Vec<u32>> {
        match self {
            Self::AddGreen => {
                for pixel in &mut pixels {
                    let green = *pixel >> 8 & 0xFF;
                    *pixel = add(*pixel, green << 16 | green);
                }
            }
            Self::Colour { factors, block_bits } => {
                let across = width.div_ceil(1 << block_bits);
                for (at, pixel) in pixels.iter_mut().enumerate() {
                    let block = ((at / width) >> block_bits) * across + ((at % width) >> block_bits);
                    let [green_to_red, green_to_blue, red_to_blue, _] = factors[block].to_le_bytes();
                    let [blue, green, red, alpha] = pixel.to_le_bytes();
                    let red = red.wrapping_add(delta(green_to_red, green));
                    let blue = blue.wrapping_add(delta(green_to_blue, green)).wrapping_add(delta(red_to_blue, red));
                    *pixel = u32::from_le_bytes([blue, green, red, alpha]);
                }
            }
            Self::Predict { modes, block_bits } => {
                let across = width.div_ceil(1 << block_bits);
                for at in 0..pixels.len() {
                    let (x, y) = (at % width, at / width);
                    let guess = match (x, y) {
                        (0, 0) => BLACK,
                        (_, 0) => pixels[at - 1],
                        (0, _) => pixels[at - width],
                        _ => {
                            let mode = modes[(y >> block_bits) * across + (x >> block_bits)].to_le_bytes()[1];
                            let above = at - width;
                            predict(mode, pixels[at - 1], pixels[above], pixels[above + 1], pixels[above - 1])
                        }
                    };
                    pixels[at] = add(pixels[at], guess);
                }
            }
            Self::Palette { colours, pack_bits } => {
                let packed_width = width.div_ceil(1 << pack_bits);
                let index_bits = 8 >> pack_bits;
                let mut out = zeroed(width * height)?;
                for (row, out) in pixels.chunks_exact(packed_width).zip(out.chunks_exact_mut(width)) {
                    for (x, out) in out.iter_mut().enumerate() {
                        let indexes = row[x >> pack_bits] >> 8 & 0xFF;
                        let index = indexes >> ((x & ((1 << pack_bits) - 1)) * index_bits) & ((1 << index_bits) - 1);
                        *out = *colours.get(index as usize).unwrap_or(&colours[0]);
                    }
                }
                return Some(out);
            }
        }
        Some(pixels)
    }
}
