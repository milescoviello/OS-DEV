use crate::Image;

const FILE_HEADER: usize = 14;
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
