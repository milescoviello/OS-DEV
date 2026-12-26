use alloc::vec::Vec;

use crate::Image;

const FILE_HEADER: usize = 14;
const HEADERS: usize = FILE_HEADER + 40;
const UNCOMPRESSED: u32 = 0;

pub fn decode(data: &[u8]) -> Option<Image> {
    let header: &[u8; 54] = data.first_chunk()?;
    let field = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
    let (start, info_size) = (field(10) as usize, field(14) as usize);
    let (width, height) = (field(18) as usize, field(22).cast_signed());
    let bits = usize::from(u16::from_le_bytes([header[28], header[29]]));
    if info_size < 40 || field(30) != UNCOMPRESSED || !matches!(bits, 8 | 24 | 32) {
        return None;
    }
    let colours = match field(46) {
        count @ 1..=256 => count as usize,
        _ => 256,
    };
    let palette = if bits == 8 { data.get(FILE_HEADER + info_size..)?.get(..colours * 4)? } else { &[] };

    let mut image = Image::new(width, height.unsigned_abs() as usize)?;
    let row_size = (bits * width).div_ceil(32) * 4;
    let pixels = data.get(start..)?.get(..row_size * image.height)?;
    let last = image.height - 1;
    for (y, to) in image.rows().enumerate() {
        let from = &pixels[if height < 0 { y } else { last - y } * row_size..];
        for (to, from) in to.iter_mut().zip(from.chunks_exact(bits / 8)) {
            let colour = if bits == 8 { palette.get(usize::from(from[0]) * 4..).unwrap_or(&[]) } else { from };
            *to = match colour {
                [blue, green, red, ..] => [*red, *green, *blue, 255],
                _ => [0, 0, 0, 255],
            };
        }
    }
    Some(image)
}

fn headers(width: usize, height: i32, bits: usize, bytes: usize) -> Option<[u8; HEADERS]> {
    let height = height.cast_unsigned() as usize;
    let words = [HEADERS + bytes, 0, HEADERS, HEADERS - FILE_HEADER, width, height, bits << 16 | 1, 0, bytes];
    let mut headers = [0; HEADERS];
    headers[..2].copy_from_slice(b"BM");
    for (place, word) in headers[2..].as_chunks_mut().0.iter_mut().zip(words) {
        *place = u32::try_from(word).ok()?.to_le_bytes();
    }
    Some(headers)
}

pub fn headers_before_pixels_from_the_top([width, height]: [usize; 2]) -> Option<[u8; HEADERS]> {
    let bytes = width.checked_mul(height)?.checked_mul(size_of::<u32>())?;
    headers(width, i32::try_from(height).ok()?.checked_neg()?, 32, bytes)
}

pub fn encode([width, height]: [usize; 2], pixel: impl Fn(usize, usize) -> u32) -> Option<Vec<u8>> {
    let row_size = width.checked_mul(3)?.checked_next_multiple_of(4)?;
    let size = row_size.checked_mul(height)?;
    let mut data = Vec::new();
    data.try_reserve_exact(size.checked_add(HEADERS)?).ok()?;
    data.extend_from_slice(&headers(width, i32::try_from(height).ok()?, 24, size)?);
    for y in (0..height).rev() {
        data.extend((0..width).flat_map(|x| pixel(x, y).to_le_bytes().into_iter().take(3)));
        data.extend(core::iter::repeat_n(0, row_size - width * 3));
    }
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_from_memory_are_a_picture() {
        let pixels = [0x112233_u32, 0x445566, 0x778899, 0xAABBCC, 0, 0xFFFFFF];
        let mut file = Vec::from(headers_before_pixels_from_the_top([3, 2]).unwrap());
        file.extend(pixels.iter().flat_map(|pixel| pixel.to_le_bytes()));
        let mut image = decode(&file).unwrap();
        assert_eq!([image.width, image.height], [3, 2]);
        let colors = image.rows().flatten().map(|&mut [red, green, blue, _]| u32::from_be_bytes([0, red, green, blue]));
        assert!(colors.eq(pixels));
    }
}
