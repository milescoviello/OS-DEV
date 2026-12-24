mod idct;

use alloc::vec::Vec;

use crate::{Image, zeroed};

const NATURAL_ORDER: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];
const MAX_DC: i64 = 1 << 20;

const START_OF_IMAGE: u8 = 0xD8;
const END_OF_IMAGE: u8 = 0xD9;
const START_OF_SCAN: u8 = 0xDA;

fn is_restart(marker: u8) -> bool {
    (0xD0..=0xD7).contains(&marker)
}

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    byte: u8,
    left: u32,
    ended: bool,
}

impl Bits<'_> {
    fn next_byte(&mut self) -> u8 {
        let Some(&byte) = self.data.get(self.at) else {
            self.ended = true;
            return 0;
        };
        if byte == 0xFF {
            if self.data.get(self.at + 1) != Some(&0) {
                self.ended = true;
                return 0;
            }
            self.at += 1;
        }
        self.at += 1;
        byte
    }

    fn bit(&mut self) -> bool {
        if self.left == 0 {
            if self.ended {
                return false;
            }
            self.byte = self.next_byte();
            self.left = 8;
        }
        self.left -= 1;
        self.byte >> self.left & 1 != 0
    }

    fn number(&mut self, bits: u8) -> i32 {
        (0..bits).fold(0, |value, _| value << 1 | i32::from(self.bit()))
    }

    fn signed(&mut self, bits: u8) -> i32 {
        let value = self.number(bits);
        if bits > 0 && value < 1 << (bits - 1) { value - (1 << bits) + 1 } else { value }
    }

    fn start(&mut self) {
        self.left = 0;
        self.ended = false;
    }

    fn skip_to(&mut self, wanted: impl Fn(u8) -> bool) -> bool {
        let rest = self.data.get(self.at..).unwrap_or_default();
        match rest.windows(2).position(|pair| pair[0] == 0xFF && wanted(pair[1])) {
            Some(skipped) => {
                self.at += skipped;
                true
            }
            None => {
                self.at = self.data.len().saturating_sub(1).max(self.at);
                false
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Huffman {
    counts: [u8; 16],
    values: [u8; 256],
}

impl Huffman {
    fn decode(&self, bits: &mut Bits) -> Option<u8> {
        let (mut code, mut first, mut index) = (0, 0, 0);
        for count in self.counts {
            code = code << 1 | i32::from(bits.bit());
            let count = i32::from(count);
            if count > 0 && code < first + count {
                return self.values.get(usize::try_from(index + code - first).ok()?).copied();
            }
            index += count;
            first = (first + count) << 1;
        }
        None
    }
}

#[derive(Default)]
struct Component {
    id: u8,
    across: usize,
    down: usize,
    quantizer: usize,
    dc_table: usize,
    ac_table: usize,
    dc: i64,
    blocks_across: usize,
    blocks_down: usize,
    own_blocks_across: usize,
    own_blocks_down: usize,
    pixels: Vec<u8>,
    coefficients: Vec<Block>,
}

type Block = [i16; 64];

impl Component {
    fn stride(&self) -> usize {
        self.blocks_across * 8
    }

    fn next_dc(&mut self, table: &Huffman, bits: &mut Bits) -> Option<i64> {
        let size = table.decode(bits).filter(|&size| size <= 16)?;
        self.dc = (self.dc + i64::from(bits.signed(size))).clamp(-MAX_DC, MAX_DC);
        Some(self.dc)
    }
}

#[derive(Default)]
struct Scan {
    components: Vec<usize>,
    first: usize,
    last: usize,
    refines: bool,
    shift: u8,
    zero_blocks: i32,
}

struct Decoder<'a> {
    bits: Bits<'a>,
    width: usize,
    height: usize,
    progressive: bool,
    components: Vec<Component>,
    most_across: usize,
    most_down: usize,
    quantizers: [[u16; 64]; 4],
    dc_tables: [Huffman; 4],
    ac_tables: [Huffman; 4],
    restart_interval: usize,
}

fn be16(data: &[u8]) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(*data.first_chunk()?)))
}

impl Decoder<'_> {
    fn read_quantizers(&mut self, mut segment: &[u8]) -> Option<()> {
        while let Some(&kind) = segment.split_off_first() {
            let table = self.quantizers.get_mut(usize::from(kind & 15))?;
            let size = if kind >> 4 != 0 { 2 } else { 1 };
            for (value, &at) in segment.split_off(..64 * size)?.chunks_exact(size).zip(&NATURAL_ORDER) {
                table[usize::from(at)] = value.iter().fold(0, |value, &byte| value << 8 | u16::from(byte));
            }
        }
        Some(())
    }

    fn read_huffman(&mut self, mut segment: &[u8]) -> Option<()> {
        while let Some(&kind) = segment.split_off_first() {
            let tables = if kind >> 4 != 0 { &mut self.ac_tables } else { &mut self.dc_tables };
            let table = tables.get_mut(usize::from(kind & 15))?;
            let (counts, rest) = segment.split_first_chunk()?;
            let total = counts.iter().map(|&count| usize::from(count)).sum();
            let (values, rest) = rest.split_at_checked(total)?;
            let mut all = [0; 256];
            all.get_mut(..total)?.copy_from_slice(values);
            *table = Huffman { counts: *counts, values: all };
            segment = rest;
        }
        Some(())
    }

    fn read_frame(&mut self, segment: &[u8]) -> Option<()> {
        let (&[8, h0, h1, w0, w1, count @ (1 | 3)], rest) = segment.split_first_chunk()? else { return None };
        self.height = usize::from(u16::from_be_bytes([h0, h1]));
        self.width = usize::from(u16::from_be_bytes([w0, w1]));
        crate::fits(self.width, self.height).then_some(())?;
        for &[id, sampling, quantizer] in rest.get(..usize::from(count) * 3)?.as_chunks().0 {
            let (across, down) = (usize::from(sampling >> 4), usize::from(sampling & 15));
            if !(1..=2).contains(&across) || !(1..=2).contains(&down) || quantizer > 3 {
                return None;
            }
            self.most_across = self.most_across.max(across);
            self.most_down = self.most_down.max(down);
            let quantizer = usize::from(quantizer);
            self.components.push(Component { id, across, down, quantizer, ..Component::default() });
        }
        let (width, height) = (self.width, self.height);
        let (most_across, most_down) = (self.most_across, self.most_down);
        for part in &mut self.components {
            part.blocks_across = width.div_ceil(8 * most_across) * part.across;
            part.blocks_down = height.div_ceil(8 * most_down) * part.down;
            part.own_blocks_across = (width * part.across).div_ceil(most_across).div_ceil(8);
            part.own_blocks_down = (height * part.down).div_ceil(most_down).div_ceil(8);
            part.pixels = zeroed(part.blocks_across * part.blocks_down * 64)?;
            if self.progressive {
                part.coefficients = Vec::new();
                part.coefficients.try_reserve_exact(part.blocks_across * part.blocks_down).ok()?;
                part.coefficients.resize(part.blocks_across * part.blocks_down, [0; 64]);
            }
        }
        Some(())
    }

    fn read_scan(&mut self, mut segment: &[u8]) -> Option<Scan> {
        let count = usize::from(*segment.split_off_first()?);
        if !(1..=self.components.len()).contains(&count) {
            return None;
        }
        let mut scan = Scan::default();
        for &[id, tables] in segment.split_off(..count * 2)?.as_chunks().0 {
            let index = self.components.iter().rposition(|part| part.id == id)?;
            let part = &mut self.components[index];
            (part.dc_table, part.ac_table) = (usize::from(tables >> 4), usize::from(tables & 15));
            if part.dc_table > 3 || part.ac_table > 3 {
                return None;
            }
            scan.components.push(index);
        }
        let &[first, last, shifts] = segment.first_chunk()?;
        (scan.first, scan.last) =
            if first > last || last > 63 { (0, 63) } else { (usize::from(first), usize::from(last)) };
        scan.refines = shifts >> 4 != 0;
        scan.shift = shifts & 15;
        (shifts >> 4 <= 13 && scan.shift <= 13).then_some(scan)
    }

    fn restart(&mut self) {
        self.bits.start();
        if self.bits.skip_to(is_restart) {
            self.bits.at += 2;
        }
        for part in &mut self.components {
            part.dc = 0;
        }
    }

    fn mcus(&self) -> (usize, usize) {
        (self.width.div_ceil(8 * self.most_across), self.height.div_ceil(8 * self.most_down))
    }

    fn baseline_block(&mut self, index: usize, x: usize, y: usize) -> Option<()> {
        let part = &mut self.components[index];
        let quantizer = &self.quantizers[part.quantizer];
        let mut block = [0; 64];
        block[0] = part.next_dc(&self.dc_tables[part.dc_table], &mut self.bits)? * i64::from(quantizer[0]);
        let mut k = 1;
        while k < 64 {
            let code = self.ac_tables[part.ac_table].decode(&mut self.bits)?;
            let (run, size) = (usize::from(code >> 4), code & 15);
            if size == 0 {
                if run != 15 {
                    break;
                }
                k += 16;
                continue;
            }
            k += run;
            let Some(&at) = NATURAL_ORDER.get(k) else { break };
            let at = usize::from(at);
            block[at] = i64::from(self.bits.signed(size)) * i64::from(quantizer[at]);
            k += 1;
        }
        let stride = part.stride();
        idct::block(&mut block, &mut part.pixels[y * 8 * stride + x * 8..], stride);
        Some(())
    }

    fn baseline(&mut self) -> Option<()> {
        self.bits.start();
        let (across, down) = self.mcus();
        for mcu in 0..across * down {
            if mcu > 0 && self.restart_interval > 0 && mcu % self.restart_interval == 0 {
                self.restart();
            }
            for index in 0..self.components.len() {
                let (columns, rows) = (self.components[index].across, self.components[index].down);
                for block in 0..columns * rows {
                    let x = mcu % across * columns + block % columns;
                    let y = mcu / across * rows + block / columns;
                    self.baseline_block(index, x, y)?;
                }
            }
        }
        Some(())
    }

    fn progressive_dc(&mut self, index: usize, block: usize, scan: &Scan) -> Option<()> {
        let part = &mut self.components[index];
        if scan.refines {
            part.coefficients[block][0] |= i16::from(self.bits.bit()) << scan.shift;
        } else {
            let dc = part.next_dc(&self.dc_tables[part.dc_table], &mut self.bits)?;
            part.coefficients[block][0] = (dc << scan.shift) as i16;
        }
        Some(())
    }

    fn progressive_ac(&mut self, index: usize, block: usize, scan: &mut Scan) -> Option<()> {
        let part = &mut self.components[index];
        let (block, table) = (&mut part.coefficients[block], &self.ac_tables[part.ac_table]);
        if scan.refines {
            return refine_ac(block, table, &mut self.bits, scan);
        }
        if scan.zero_blocks > 0 {
            scan.zero_blocks -= 1;
            return Some(());
        }
        let mut k = scan.first;
        while k <= scan.last {
            let code = table.decode(&mut self.bits)?;
            let (run, size) = (code >> 4, code & 15);
            if size == 0 {
                if run < 15 {
                    scan.zero_blocks = (1 << run) - 1 + self.bits.number(run);
                    break;
                }
                k += 16;
                continue;
            }
            k += usize::from(run);
            if k > scan.last {
                break;
            }
            block[usize::from(NATURAL_ORDER[k])] = (self.bits.signed(size) << scan.shift) as i16;
            k += 1;
        }
        Some(())
    }

    fn progressive_scan(&mut self, mut scan: Scan) -> Option<()> {
        self.bits.start();
        for &index in &scan.components {
            self.components[index].dc = 0;
        }
        let is_dc = scan.first == 0;
        if is_dc && scan.last != 0 || !is_dc && scan.components.len() > 1 {
            return None;
        }
        let interval = self.restart_interval;
        if let [index] = scan.components[..] {
            let part = &self.components[index];
            let (across, down, stride) = (part.own_blocks_across, part.own_blocks_down, part.blocks_across);
            for block in 0..across * down {
                let at = block / across * stride + block % across;
                if is_dc {
                    self.progressive_dc(index, at, &scan)?
                } else {
                    self.progressive_ac(index, at, &mut scan)?
                }
                if interval > 0 && (block + 1) % interval == 0 {
                    self.restart();
                    scan.zero_blocks = 0;
                }
            }
            return Some(());
        }
        let (across, down) = self.mcus();
        for mcu in 0..across * down {
            for &index in &scan.components {
                let part = &self.components[index];
                let (columns, rows, stride) = (part.across, part.down, part.blocks_across);
                for block in 0..columns * rows {
                    let x = mcu % across * columns + block % columns;
                    let y = mcu / across * rows + block / columns;
                    self.progressive_dc(index, y * stride + x, &scan)?;
                }
            }
            if interval > 0 && (mcu + 1) % interval == 0 {
                self.restart();
            }
        }
        Some(())
    }

    fn finish_progressive(&mut self) {
        for part in &mut self.components {
            let stride = part.stride();
            for (index, coefficients) in part.coefficients.iter().enumerate() {
                let mut block = [0; 64];
                for ((to, &from), &scale) in block.iter_mut().zip(coefficients).zip(&self.quantizers[part.quantizer]) {
                    *to = i64::from(from) * i64::from(scale);
                }
                let (x, y) = (index % part.blocks_across, index / part.blocks_across);
                idct::block(&mut block, &mut part.pixels[y * 8 * stride + x * 8..], stride);
            }
        }
    }

    fn image(&self) -> Option<Image> {
        let mut image = Image::new(self.width, self.height)?;
        let row = |part: usize, y: usize| {
            let part = &self.components[part];
            let (shift, y) = (usize::from(part.across < self.most_across), y * part.down / self.most_down);
            (&part.pixels[y * part.stride()..], shift)
        };
        for (y, out) in image.rows().enumerate() {
            let (light, light_shift) = row(0, y);
            if self.components.len() == 1 {
                for (to, &light) in out.iter_mut().zip(light) {
                    *to = [light, light, light, 255];
                }
                continue;
            }
            let ((blue, blue_shift), (red, red_shift)) = (row(1, y), row(2, y));
            for (x, to) in out.iter_mut().enumerate() {
                let light = i32::from(light[x >> light_shift]);
                let blue = i32::from(blue[x >> blue_shift]) - 128;
                let red = i32::from(red[x >> red_shift]) - 128;
                let rgb = [
                    light + ((91881 * red) >> 16),
                    light - ((22554 * blue + 46802 * red) >> 16),
                    light + ((116130 * blue) >> 16),
                ];
                let [red, green, blue] = rgb.map(|value| value.clamp(0, 255) as u8);
                *to = [red, green, blue, 255];
            }
        }
        Some(image)
    }
}

fn refine_ac(block: &mut Block, table: &Huffman, bits: &mut Bits, scan: &mut Scan) -> Option<()> {
    let bit = 1 << scan.shift;
    let refine = |value: &mut i16, bits: &mut Bits| {
        if bits.bit() && *value & bit == 0 {
            *value = value.wrapping_add(if *value > 0 { bit } else { -bit });
        }
    };
    let mut order = NATURAL_ORDER[scan.first..=scan.last].iter().map(|&at| usize::from(at));
    if scan.zero_blocks > 0 {
        scan.zero_blocks -= 1;
        for at in order {
            if block[at] != 0 {
                refine(&mut block[at], bits);
            }
        }
        return Some(());
    }
    while order.len() > 0 {
        let code = table.decode(bits)?;
        let (mut run, size) = (code >> 4, code & 15);
        let value = if size != 0 {
            if bits.bit() { bit } else { -bit }
        } else {
            if run < 15 {
                scan.zero_blocks = (1 << run) - 1 + bits.number(run);
                run = 64;
            }
            0
        };
        for at in &mut order {
            if block[at] != 0 {
                refine(&mut block[at], bits);
            } else if run == 0 {
                block[at] = value;
                break;
            } else {
                run -= 1;
            }
        }
    }
    Some(())
}

pub fn decode(data: &[u8]) -> Option<Image> {
    let no_table = Huffman { counts: [0; 16], values: [0; 256] };
    let mut decoder = Decoder {
        bits: Bits { data, at: 2, byte: 0, left: 0, ended: false },
        width: 0,
        height: 0,
        progressive: false,
        components: Vec::new(),
        most_across: 1,
        most_down: 1,
        quantizers: [[0; 64]; 4],
        dc_tables: [no_table; 4],
        ac_tables: [no_table; 4],
        restart_interval: 0,
    };
    data.starts_with(&[0xFF, START_OF_IMAGE]).then_some(())?;
    loop {
        let &[mark, marker] = data.get(decoder.bits.at..)?.first_chunk()?;
        if mark != 0xFF {
            decoder.bits.at += 1;
            continue;
        }
        decoder.bits.at += 2;
        if marker == END_OF_IMAGE && decoder.progressive && !decoder.components.is_empty() {
            decoder.finish_progressive();
            return decoder.image();
        }
        if marker == END_OF_IMAGE {
            return None;
        }
        if marker == 0x01 || is_restart(marker) {
            continue;
        }
        let rest = data.get(decoder.bits.at..)?;
        let segment = rest.get(2..be16(rest)?)?;
        decoder.bits.at += 2 + segment.len();
        match marker {
            0xDB => decoder.read_quantizers(segment)?,
            0xC0..=0xC2 if decoder.components.is_empty() => {
                decoder.progressive = marker == 0xC2;
                decoder.read_frame(segment)?;
            }
            0xC0..=0xC2 => return None,
            0xC4 => decoder.read_huffman(segment)?,
            0xDD => decoder.restart_interval = be16(segment)?,
            START_OF_SCAN => {
                let scan = decoder.read_scan(segment)?;
                if !decoder.progressive {
                    decoder.baseline()?;
                    return decoder.image();
                }
                decoder.progressive_scan(scan)?;
                decoder.bits.skip_to(|marker| marker != 0 && !is_restart(marker));
            }
            _ => {}
        }
    }
}
