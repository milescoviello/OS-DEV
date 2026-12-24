use alloc::vec::Vec;

use crate::{Image, fits, zeroed};

const MAX_CODES: usize = 4096;
const MAX_FRAME_SIDE: usize = 4096;
const MAX_ANIMATION_PIXELS: usize = 2 << 20;
const BLANK: [u8; 4] = [255, 255, 255, 0];
const CLEAR_FRAME: u8 = 2;

struct Codes<'a> {
    data: &'a [u8],
    left_in_block: u8,
    buffer: u32,
    bits: u32,
}

impl Codes<'_> {
    fn byte(&mut self) -> Option<u8> {
        if self.left_in_block == 0 {
            self.left_in_block = *self.data.split_off_first()?;
        }
        self.left_in_block = self.left_in_block.checked_sub(1)?;
        self.data.split_off_first().copied()
    }

    fn next(&mut self, size: u32) -> Option<usize> {
        while self.bits < size {
            self.buffer |= u32::from(self.byte()?) << self.bits;
            self.bits += 8;
        }
        let code = self.buffer & ((1 << size) - 1);
        self.buffer >>= size;
        self.bits -= size;
        Some(code as usize)
    }
}

struct Dictionary {
    prefix: Vec<u16>,
    suffix: Vec<u8>,
    reversed: Vec<u8>,
}

fn unpack(codes: &mut Codes, dictionary: &mut Dictionary, smallest: u8, out: &mut [u8]) -> Option<()> {
    if !(2..=8).contains(&smallest) {
        return None;
    }
    let clear = 1 << smallest;
    let first_size = u32::from(smallest) + 1;
    let Dictionary { prefix, suffix, reversed } = dictionary;
    let (mut size, mut next, mut last) = (first_size, clear + 2, None);
    let mut first = 0;
    let mut out = out.iter_mut();
    while let Some(code) = codes.next(size) {
        if code == clear {
            (size, next, last) = (first_size, clear + 2, None);
            continue;
        }
        if code == clear + 1 {
            break;
        }
        let Some(previous) = last.replace(code) else {
            if code > clear {
                return None;
            }
            first = code as u8;
            if let Some(out) = out.next() {
                *out = first;
            }
            continue;
        };
        let mut len = 0;
        let mut walk = code;
        if code >= next {
            reversed[0] = first;
            len = 1;
            walk = previous;
        }
        while walk >= clear {
            *reversed.get_mut(len)? = suffix[walk];
            len += 1;
            walk = usize::from(prefix[walk]);
        }
        first = walk as u8;
        *reversed.get_mut(len)? = first;
        for (from, to) in reversed[..=len].iter().rev().zip(&mut out) {
            *to = *from;
        }
        if next < MAX_CODES {
            prefix[next] = previous as u16;
            suffix[next] = first;
            next += 1;
            if next == 1 << size && size < 12 {
                size += 1;
            }
        }
    }
    out.next().is_none().then_some(())
}

struct Frame<'a> {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    interlaced: bool,
    palette: &'a [[u8; 3]],
    transparent: Option<u8>,
    delay: u16,
    disposal: u8,
    pixels: Vec<u8>,
}

impl Frame<'_> {
    fn rows(&self) -> impl Iterator<Item = (usize, &[u8])> {
        let passes: &[(usize, usize)] = if self.interlaced { &[(0, 8), (4, 8), (2, 4), (1, 2)] } else { &[(0, 1)] };
        let order = passes.iter().flat_map(|&(start, step)| (start..self.height).step_by(step));
        order.zip(self.pixels.chunks_exact(self.width))
    }

    fn rgb(&self, index: u8) -> [u8; 3] {
        self.palette.get(usize::from(index)).copied().unwrap_or_default()
    }
}

struct Reader<'a> {
    width: usize,
    height: usize,
    palette: Option<&'a [[u8; 3]]>,
    rest: &'a [u8],
    dictionary: Dictionary,
}

fn palette<'a>(rest: &mut &'a [u8], flags: u8) -> Option<&'a [[u8; 3]]> {
    let colours = 2 << (flags & 7);
    Some(rest.split_off(..colours * 3)?.as_chunks().0)
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        let ([b'G', b'I', b'F', b'8', _, _, w0, w1, h0, h1, flags, _, _], mut rest) = data.split_first_chunk()? else {
            return None;
        };
        let palette = if flags & 0x80 != 0 { Some(palette(&mut rest, *flags)?) } else { None };
        let [width, height] = [[*w0, *w1], [*h0, *h1]].map(|side| usize::from(u16::from_le_bytes(side)));
        let dictionary =
            Dictionary { prefix: zeroed(MAX_CODES)?, suffix: zeroed(MAX_CODES)?, reversed: zeroed(MAX_CODES)? };
        Some(Self { width, height, palette, rest, dictionary })
    }

    fn skip_blocks(&mut self) -> Option<()> {
        while let Some(&len @ 1..) = self.rest.split_off_first() {
            self.rest = self.rest.get(usize::from(len)..)?;
        }
        Some(())
    }

    fn skip_rest_of_pixels(&mut self) {
        while let Some((&len, after)) = self.rest.split_first()
            && let Some(after) = after.get(usize::from(len)..)
        {
            self.rest = after;
            if len == 0 {
                break;
            }
        }
    }

    fn next(&mut self) -> Option<Option<Frame<'a>>> {
        let (mut transparent, mut delay, mut disposal) = (None, 0, 0);
        loop {
            match self.rest.split_off_first() {
                None | Some(0x3B) => return Some(None),
                Some(0x2C) => break,
                Some(0x21) => {
                    let Some(label) = self.rest.split_off_first() else { return Some(None) };
                    if let (0xF9, Some(&[4..=255, flags, d0, d1, index])) = (label, self.rest.first_chunk()) {
                        transparent = (flags & 1 != 0).then_some(index);
                        delay = u16::from_le_bytes([d0, d1]);
                        disposal = flags >> 2 & 7;
                    }
                    self.skip_blocks()?;
                }
                Some(_) => return None,
            }
        }
        let (&[l0, l1, t0, t1, w0, w1, h0, h1, flags], rest) = self.rest.split_first_chunk()?;
        self.rest = rest;
        let [left, top, width, height] =
            [[l0, l1], [t0, t1], [w0, w1], [h0, h1]].map(|value| usize::from(u16::from_le_bytes(value)));
        let palette = if flags & 0x80 != 0 { palette(&mut self.rest, flags)? } else { self.palette? };
        if width == 0 || height == 0 || width > MAX_FRAME_SIDE || width * height > self.width * self.height {
            return None;
        }
        let mut pixels = zeroed(width * height)?;
        let smallest = *self.rest.split_off_first()?;
        let mut codes = Codes { data: self.rest, left_in_block: 0, buffer: 0, bits: 0 };
        unpack(&mut codes, &mut self.dictionary, smallest, &mut pixels)?;
        self.rest = codes.data;
        Some(Some(Frame {
            left,
            top,
            width,
            height,
            interlaced: flags & 0x40 != 0,
            palette,
            transparent,
            delay,
            disposal,
            pixels,
        }))
    }
}

pub fn decode(data: &[u8]) -> Option<Image> {
    let mut reader = Reader::new(data)?;
    fits(reader.width, reader.height).then_some(())?;
    let frame = reader.next()??;
    let mut image = Image::new(frame.width, frame.height)?;
    let pixels = image.rgba.as_chunks_mut().0;
    for (y, row) in frame.rows() {
        for (to, &index) in pixels[y * frame.width..].iter_mut().zip(row) {
            let [red, green, blue] = frame.rgb(index);
            *to = [red, green, blue, if frame.transparent == Some(index) { 0 } else { 255 }];
        }
    }
    Some(image)
}

pub struct Animation {
    pub width: usize,
    pub height: usize,
    pub frames: usize,
}

pub fn decode_animation(data: &[u8], out: &mut [u8], delays: &mut [i32]) -> Option<Animation> {
    let mut reader = Reader::new(data)?;
    let (width, height) = (reader.width, reader.height);
    if width == 0 || height == 0 || width.max(height) > MAX_FRAME_SIDE || width * height > MAX_ANIMATION_PIXELS {
        return None;
    }
    let mut canvas: Vec<[u8; 4]> = zeroed(width * height)?;
    canvas.fill(BLANK);
    let (mut frames, limit) = (0, delays.len());
    let mut last: Option<Frame> = None;
    let mut room = out.chunks_exact_mut(width * height * 4).zip(delays);
    while frames < limit
        && let Some(frame) = reader.next()?
    {
        if frame.left + frame.width > width || frame.top + frame.height > height {
            return None;
        }
        if let Some(last) = last.filter(|last| last.disposal == CLEAR_FRAME) {
            for row in canvas.chunks_exact_mut(width).skip(last.top).take(last.height) {
                row[last.left..][..last.width].fill(BLANK);
            }
        }
        for (y, row) in frame.rows() {
            for (to, &index) in canvas[(frame.top + y) * width + frame.left..].iter_mut().zip(row) {
                if frame.transparent != Some(index) {
                    let [red, green, blue] = frame.rgb(index);
                    *to = [red, green, blue, 255];
                }
            }
        }
        let Some((out, delay)) = room.next() else { break };
        out.copy_from_slice(canvas.as_flattened());
        *delay = i32::from(frame.delay);
        frames += 1;
        reader.skip_rest_of_pixels();
        last = Some(frame);
    }
    (frames > 0).then_some(Animation { width, height, frames })
}
