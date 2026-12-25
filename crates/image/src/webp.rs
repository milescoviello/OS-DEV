mod bits;
mod transform;
mod tree;

use alloc::vec::Vec;

use crate::{Image, fits, zeroed};
use bits::Bits;
use transform::Transform;
use tree::Tree;

const SIGNATURE: u8 = 0x2F;
const LITERALS: usize = 256;
const LENGTH_CODES: usize = 24;
const DISTANCE_CODES: usize = 40;
const MAX_CACHE_BITS: u32 = 12;
const MAX_ALPHABET: usize = LITERALS + LENGTH_CODES + (1 << MAX_CACHE_BITS);
const MAX_GROUPS: usize = 64;

const NEARBY: [u8; 120] = [
    0x18, 0x07, 0x17, 0x19, 0x28, 0x06, 0x27, 0x29, 0x16, 0x1a, 0x26, 0x2a, 0x38, 0x05, 0x37, 0x39, 0x15, 0x1b, 0x36,
    0x3a, 0x25, 0x2b, 0x48, 0x04, 0x47, 0x49, 0x14, 0x1c, 0x35, 0x3b, 0x46, 0x4a, 0x24, 0x2c, 0x58, 0x45, 0x4b, 0x34,
    0x3c, 0x03, 0x57, 0x59, 0x13, 0x1d, 0x56, 0x5a, 0x23, 0x2d, 0x44, 0x4c, 0x55, 0x5b, 0x33, 0x3d, 0x68, 0x02, 0x67,
    0x69, 0x12, 0x1e, 0x66, 0x6a, 0x22, 0x2e, 0x54, 0x5c, 0x43, 0x4d, 0x65, 0x6b, 0x32, 0x3e, 0x78, 0x01, 0x77, 0x79,
    0x53, 0x5d, 0x11, 0x1f, 0x64, 0x6c, 0x42, 0x4e, 0x76, 0x7a, 0x21, 0x2f, 0x75, 0x7b, 0x31, 0x3f, 0x63, 0x6d, 0x52,
    0x5e, 0x00, 0x74, 0x7c, 0x41, 0x4f, 0x10, 0x20, 0x62, 0x6e, 0x30, 0x73, 0x7d, 0x51, 0x5f, 0x40, 0x72, 0x7e, 0x61,
    0x6f, 0x50, 0x71, 0x7f, 0x60, 0x70,
];

struct Trees {
    green: Tree,
    red: Tree,
    blue: Tree,
    alpha: Tree,
    distance: Tree,
}

struct Cache {
    colours: Vec<u32>,
    bits: u32,
}

impl Cache {
    fn read(bits: &mut Bits) -> Option<Self> {
        if !bits.flag()? {
            return Some(Self { colours: Vec::new(), bits: 0 });
        }
        let size = bits.number(4)?;
        (1..=MAX_CACHE_BITS).contains(&size).then_some(())?;
        Some(Self { colours: zeroed(1 << size)?, bits: size })
    }

    fn add(&mut self, colour: u32) {
        if !self.colours.is_empty() {
            self.colours[(colour.wrapping_mul(0x1E35_A7BD) >> (32 - self.bits)) as usize] = colour;
        }
    }
}

struct Groups {
    trees: Vec<Trees>,
    map: Vec<u32>,
    block_bits: u32,
    across: usize,
}

impl Groups {
    fn read(bits: &mut Bits, width: usize, height: usize, nested: bool, cache: usize) -> Option<Self> {
        let mut groups = Self { trees: Vec::new(), map: Vec::new(), block_bits: 0, across: 0 };
        let mut count = 1;
        if !nested && bits.flag()? {
            groups.block_bits = bits.number(3)? + 2;
            groups.across = width.div_ceil(1 << groups.block_bits);
            groups.map = pixels(bits, groups.across, height.div_ceil(1 << groups.block_bits), true)?;
            for group in &mut groups.map {
                *group = *group >> 8 & 0xFFFF;
                count = count.max(*group as usize + 1);
            }
        }
        if count > MAX_GROUPS {
            return None;
        }
        groups.trees.try_reserve_exact(count).ok()?;
        let mut lengths = zeroed(MAX_ALPHABET)?;
        for _ in 0..count {
            groups.trees.push(Trees {
                green: Tree::read(bits, &mut lengths[..LITERALS + LENGTH_CODES + cache])?,
                red: Tree::read(bits, &mut lengths[..LITERALS])?,
                blue: Tree::read(bits, &mut lengths[..LITERALS])?,
                alpha: Tree::read(bits, &mut lengths[..LITERALS])?,
                distance: Tree::read(bits, &mut lengths[..DISTANCE_CODES])?,
            });
        }
        Some(groups)
    }

    fn at(&self, x: usize, y: usize) -> &Trees {
        let group = self.map.get((y >> self.block_bits) * self.across + (x >> self.block_bits));
        &self.trees[group.map_or(0, |&group| group as usize)]
    }
}

fn number_from_code(bits: &mut Bits, code: usize) -> Option<usize> {
    if code < 4 {
        return Some(code + 1);
    }
    let extra = (code as u32 - 2) >> 1;
    Some(((2 + (code & 1)) << extra) + 1 + bits.number(extra)? as usize)
}

fn distance(number: usize, width: usize) -> usize {
    match NEARBY.get(number - 1) {
        Some(&near) => {
            let (up, left) = (usize::from(near >> 4), usize::from(near & 15));
            (up * width + 8).saturating_sub(left).max(1)
        }
        None => number - NEARBY.len(),
    }
}

fn pixels(bits: &mut Bits, width: usize, height: usize, nested: bool) -> Option<Vec<u32>> {
    let mut transforms = Vec::new();
    if !nested {
        while bits.flag()? {
            let transform = Transform::read(bits, width, height)?;
            if transforms.iter().any(|earlier: &Transform| earlier.kind() == transform.kind()) {
                return None;
            }
            transforms.try_reserve(1).ok()?;
            transforms.push(transform);
        }
    }
    let packed_width = transforms.iter().find_map(|transform| transform.packed_width(width));
    if packed_width.is_some() && transforms.iter().any(Transform::is_by_block) {
        return None;
    }
    let across = packed_width.unwrap_or(width);

    let mut cache = Cache::read(bits)?;
    let groups = Groups::read(bits, across, height, nested, cache.colours.len())?;
    let mut out = zeroed(across * height)?;
    let mut at = 0;
    while at < out.len() {
        let trees = groups.at(at % across, at / across);
        let symbol = usize::from(trees.green.symbol(bits)?);
        let colour = if symbol < LITERALS {
            let red = trees.red.symbol(bits)?;
            let blue = trees.blue.symbol(bits)?;
            let alpha = trees.alpha.symbol(bits)?;
            u32::from(alpha) << 24 | u32::from(red) << 16 | (symbol as u32) << 8 | u32::from(blue)
        } else if symbol < LITERALS + LENGTH_CODES {
            let len = number_from_code(bits, symbol - LITERALS)?;
            let code = usize::from(trees.distance.symbol(bits)?);
            let back = distance(number_from_code(bits, code)?, across);
            if back > at || len > out.len() - at {
                return None;
            }
            for to in at..at + len {
                out[to] = out[to - back];
                cache.add(out[to]);
            }
            at += len;
            continue;
        } else {
            *cache.colours.get(symbol - LITERALS - LENGTH_CODES)?
        };
        out[at] = colour;
        cache.add(colour);
        at += 1;
    }
    transforms.iter().rev().try_fold(out, |pixels, transform| transform.undo(pixels, width, height))
}

fn lossless_chunk(data: &[u8]) -> Option<&[u8]> {
    let mut rest = data.get(12..)?;
    loop {
        let (&[k0, k1, k2, k3, l0, l1, l2, l3], after) = rest.split_first_chunk()?;
        let len = u32::from_le_bytes([l0, l1, l2, l3]) as usize;
        let chunk = after.get(..len)?;
        match &[k0, k1, k2, k3] {
            b"VP8 " => return None,
            b"VP8L" => return Some(chunk),
            _ => rest = after.get(len + (len & 1)..)?,
        }
    }
}

pub fn decode(data: &[u8]) -> Option<Image> {
    let (&SIGNATURE, stream) = lossless_chunk(data)?.split_first()? else { return None };
    let mut bits = Bits::new(stream);
    let width = bits.number(14)? as usize + 1;
    let height = bits.number(14)? as usize + 1;
    let _uses_alpha = bits.flag()?;
    if bits.number(3)? != 0 || !fits(width, height) {
        return None;
    }
    let pixels = pixels(&mut bits, width, height, false)?;
    let mut image = Image::new(width, height)?;
    for (to, from) in image.rgba.as_chunks_mut().0.iter_mut().zip(pixels) {
        let [blue, green, red, alpha] = from.to_le_bytes();
        *to = [red, green, blue, alpha];
    }
    Some(image)
}
