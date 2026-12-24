use codec::crc32;
use codec::deflate::{Matcher, deflate};
use codec::inflate::inflate;

use alloc::vec::Vec;

use crate::{Image, zeroed};

const SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const ZLIB_HEADER: [u8; 2] = [0x78, 0x01];
const MAX_SIDE_WRITTEN: usize = 32768;

const GREY: u8 = 0;
const RGB: u8 = 2;
const PALETTE: u8 = 3;
const GREY_ALPHA: u8 = 4;
const RGB_ALPHA: u8 = 6;

struct Pass {
    x: usize,
    y: usize,
    step_x: usize,
    step_y: usize,
}

const fn pass(x: usize, y: usize, step_x: usize, step_y: usize) -> Pass {
    Pass { x, y, step_x, step_y }
}

const WHOLE: [Pass; 1] = [pass(0, 0, 1, 1)];
const INTERLACED: [Pass; 7] = [
    pass(0, 0, 8, 8),
    pass(4, 0, 8, 8),
    pass(0, 4, 4, 8),
    pass(2, 0, 4, 4),
    pass(0, 2, 2, 4),
    pass(1, 0, 2, 2),
    pass(0, 1, 1, 2),
];

struct Header {
    width: usize,
    height: usize,
    colour: u8,
    interlaced: bool,
}

impl Header {
    fn read(chunk: &[u8]) -> Option<Self> {
        let &[w0, w1, w2, w3, h0, h1, h2, h3, 8, colour, _, _, interlaced @ 0..=1] = chunk.first_chunk()? else {
            return None;
        };
        matches!(colour, GREY | RGB | PALETTE | GREY_ALPHA | RGB_ALPHA).then_some(Self {
            width: u32::from_be_bytes([w0, w1, w2, w3]) as usize,
            height: u32::from_be_bytes([h0, h1, h2, h3]) as usize,
            colour,
            interlaced: interlaced == 1,
        })
    }

    fn pixel_size(&self) -> usize {
        match self.colour {
            GREY | PALETTE => 1,
            GREY_ALPHA => 2,
            RGB => 3,
            _ => 4,
        }
    }

    fn passes(&self) -> impl Iterator<Item = (&'static Pass, usize, usize)> {
        let passes: &[Pass] = if self.interlaced { &INTERLACED } else { &WHOLE };
        passes.iter().filter_map(|pass| {
            let across = self.width.checked_sub(pass.x)?.div_ceil(pass.step_x);
            let down = self.height.checked_sub(pass.y)?.div_ceil(pass.step_y);
            (across > 0 && down > 0).then_some((pass, across, down))
        })
    }
}

struct Colours<'a> {
    kind: u8,
    palette: &'a [[u8; 3]],
    transparent: &'a [u8],
}

impl Colours<'_> {
    fn alpha_unless_key(&self, pixel: &[u8]) -> u8 {
        let keys = self.transparent.as_chunks::<2>().0;
        let is_key = keys.len() >= pixel.len() && keys.iter().zip(pixel).all(|(key, value)| key[1] == *value);
        if is_key { 0 } else { 255 }
    }

    fn rgba(&self, pixel: &[u8]) -> [u8; 4] {
        match *pixel {
            [index] if self.kind == PALETTE => {
                let index = if usize::from(index) < self.palette.len() { usize::from(index) } else { 0 };
                let [red, green, blue] = self.palette[index];
                [red, green, blue, self.transparent.get(index).copied().unwrap_or(255)]
            }
            [grey] => [grey, grey, grey, self.alpha_unless_key(pixel)],
            [grey, alpha] => [grey, grey, grey, alpha],
            [red, green, blue] => [red, green, blue, self.alpha_unless_key(pixel)],
            [red, green, blue, alpha, ..] => [red, green, blue, alpha],
            [] => [0; 4],
        }
    }
}

fn paeth(left: u8, above: u8, corner: u8) -> u8 {
    let guess = i16::from(left) + i16::from(above) - i16::from(corner);
    let [to_left, to_above, to_corner] = [left, above, corner].map(|value| (guess - i16::from(value)).abs());
    if to_left <= to_above && to_left <= to_corner {
        left
    } else if to_above <= to_corner {
        above
    } else {
        corner
    }
}

fn add_guesses(row: &mut [u8], above: &[u8], size: usize, guess: impl Fn(u8, u8, u8) -> u8) {
    for i in 0..row.len() {
        let (left, corner) = if i >= size { (row[i - size], above[i - size]) } else { (0, 0) };
        row[i] = row[i].wrapping_add(guess(left, above[i], corner));
    }
}

fn unfilter(filter: u8, row: &mut [u8], above: &[u8], size: usize) -> Option<()> {
    match filter {
        0 => {}
        1 => add_guesses(row, above, size, |left, _, _| left),
        2 => add_guesses(row, above, size, |_, above, _| above),
        3 => add_guesses(row, above, size, |left, above, _| left.midpoint(above)),
        4 => add_guesses(row, above, size, paeth),
        _ => return None,
    }
    Some(())
}

pub fn decode(data: &[u8]) -> Option<Image> {
    let mut rest = data.strip_prefix(&SIGNATURE)?;
    let mut header = None;
    let mut palette: &[u8] = &[];
    let mut transparent: &[u8] = &[];
    let mut packed: Vec<u8> = Vec::new();
    while let Some((&[l0, l1, l2, l3, kind @ ..], after)) = rest.split_first_chunk::<8>() {
        let (chunk, after) = after.split_at_checked(u32::from_be_bytes([l0, l1, l2, l3]) as usize)?;
        rest = after.get(4..)?;
        match &kind {
            b"IHDR" => header = Some(Header::read(chunk)?),
            b"PLTE" => palette = &chunk[..chunk.len().min(256 * 3)],
            b"tRNS" => transparent = &chunk[..chunk.len().min(256)],
            b"IDAT" => {
                packed.try_reserve(chunk.len()).ok()?;
                packed.extend_from_slice(chunk);
            }
            b"IEND" => break,
            _ => {}
        }
    }
    let header = header?;
    let colours = Colours { kind: header.colour, palette: palette.as_chunks().0, transparent };
    if header.colour == PALETTE && colours.palette.is_empty() {
        return None;
    }

    let mut image = Image::new(header.width, header.height)?;
    let size = header.pixel_size();
    let mut raw = zeroed(header.passes().map(|(_, across, down)| (across * size + 1) * down).sum())?;
    if inflate(packed.get(ZLIB_HEADER.len()..)?, &mut raw)? != raw.len() {
        return None;
    }
    let nothing_above = zeroed(header.width * size)?;
    let mut rest = &mut raw[..];
    for (pass, across, down) in header.passes() {
        let (rows, after) = rest.split_at_mut((across * size + 1) * down);
        rest = after;
        let mut above = &nothing_above[..];
        for (row, to) in rows.chunks_exact_mut(across * size + 1).zip(image.rows().skip(pass.y).step_by(pass.step_y)) {
            let (filter, row) = row.split_first_mut()?;
            unfilter(*filter, row, above, size)?;
            above = row;
            for (from, to) in above.chunks_exact(size).zip(to.iter_mut().skip(pass.x).step_by(pass.step_x)) {
                *to = colours.rgba(from);
            }
        }
    }
    Some(image)
}

fn adler32(data: &[u8]) -> u32 {
    const MODULUS: u32 = 65521;
    let (mut low, mut high) = (1, 0);
    for block in data.chunks(4096) {
        for &byte in block {
            low += u32::from(byte);
            high += low;
        }
        low %= MODULUS;
        high %= MODULUS;
    }
    high << 16 | low
}

fn write_chunk(out: &mut [u8], kind: &[u8; 4], len: usize) {
    out[..4].copy_from_slice(&(len as u32).to_be_bytes());
    out[4..8].copy_from_slice(kind);
    let crc = crc32(&out[4..8 + len]);
    out[8 + len..12 + len].copy_from_slice(&crc.to_be_bytes());
}

pub fn encode(matcher: &mut Matcher, rgb: &[u8], width: usize, out: &mut [u8]) -> Option<usize> {
    const HEADER_CHUNK: usize = SIGNATURE.len();
    const DATA_CHUNK: usize = HEADER_CHUNK + 12 + 13;
    const DATA: usize = DATA_CHUNK + 8;
    const BODY: usize = DATA + ZLIB_HEADER.len();

    let height = rgb.len().checked_div(width * 3)?;
    if height == 0 || width > MAX_SIDE_WRITTEN || height > MAX_SIDE_WRITTEN {
        return None;
    }
    let mut rows = zeroed((width * 3 + 1) * height)?;
    for (to, from) in rows.chunks_exact_mut(width * 3 + 1).zip(rgb.chunks_exact(width * 3)) {
        to[1..].copy_from_slice(from);
    }

    let body = deflate(matcher, &rows, out.get_mut(BODY..)?)?;
    let checksum = BODY + body;
    let end_chunk = checksum + 4 + 4;
    let out = out.get_mut(..end_chunk + 12)?;
    out[..HEADER_CHUNK].copy_from_slice(&SIGNATURE);
    let header = &mut out[HEADER_CHUNK..DATA_CHUNK];
    header[8..12].copy_from_slice(&(width as u32).to_be_bytes());
    header[12..16].copy_from_slice(&(height as u32).to_be_bytes());
    header[16..21].copy_from_slice(&[8, RGB, 0, 0, 0]);
    write_chunk(header, b"IHDR", 13);
    out[DATA..BODY].copy_from_slice(&ZLIB_HEADER);
    out[checksum..checksum + 4].copy_from_slice(&adler32(&rows).to_be_bytes());
    write_chunk(&mut out[DATA_CHUNK..], b"IDAT", checksum + 4 - DATA);
    write_chunk(&mut out[end_chunk..], b"IEND", 0);
    Some(end_chunk + 12)
}
