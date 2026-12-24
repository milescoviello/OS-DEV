use crate::{DISTANCES, END_OF_BLOCK, FIXED_DISTANCES, FIXED_LITERALS, LENGTHS};

const MAX_BITS: usize = 15;
const LENGTH_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

struct Bits<'a> {
    input: &'a [u8],
    buffer: u32,
    count: u32,
}

impl<'a> Bits<'a> {
    fn take(&mut self, count: u32) -> Option<u32> {
        while self.count < count {
            let (&byte, rest) = self.input.split_first()?;
            self.input = rest;
            self.buffer |= u32::from(byte) << self.count;
            self.count += 8;
        }
        let value = self.buffer & ((1 << count) - 1);
        self.buffer >>= count;
        self.count -= count;
        Some(value)
    }

    fn stored_block(&mut self) -> Option<&'a [u8]> {
        (self.buffer, self.count) = (0, 0);
        let (header, rest) = self.input.split_first_chunk::<4>()?;
        let (block, rest) = rest.split_at_checked(usize::from(u16::from_le_bytes([header[0], header[1]])))?;
        self.input = rest;
        Some(block)
    }
}

struct Code {
    counts: [u16; MAX_BITS + 1],
    symbols: [u16; 288],
}

impl Code {
    fn new(lengths: &[u8]) -> Self {
        let (mut counts, mut symbols) = ([0; MAX_BITS + 1], [0; 288]);
        lengths.iter().for_each(|&length| counts[usize::from(length)] += 1);
        counts[0] = 0;
        let mut next = [0; MAX_BITS + 1];
        for bits in 1..MAX_BITS {
            next[bits + 1] = next[bits] + usize::from(counts[bits]);
        }
        for (symbol, &length) in (0..).zip(lengths).filter(|(_, length)| **length > 0) {
            let at = &mut next[usize::from(length)];
            symbols[*at] = symbol;
            *at += 1;
        }
        Self { counts, symbols }
    }

    fn decode(&self, bits: &mut Bits) -> Option<u16> {
        let (mut code, mut first, mut index) = (0, 0, 0);
        for &count in &self.counts[1..] {
            code |= bits.take(1)?;
            let count = u32::from(count);
            if code < first + count {
                return Some(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

struct Output<'a> {
    bytes: &'a mut [u8],
    len: usize,
}

impl Output<'_> {
    fn push(&mut self, bytes: &[u8]) -> Option<()> {
        self.bytes.get_mut(self.len..self.len + bytes.len())?.copy_from_slice(bytes);
        self.len += bytes.len();
        Some(())
    }

    fn repeat(&mut self, len: usize, distance: usize) -> Option<()> {
        let start = self.len.checked_sub(distance)?;
        let window = self.bytes.get_mut(start..self.len + len)?;
        for i in 0..len {
            window[distance + i] = window[i];
        }
        self.len += len;
        Some(())
    }
}

fn compressed_block(bits: &mut Bits, literals: &Code, distances: &Code, out: &mut Output) -> Option<()> {
    loop {
        match literals.decode(bits)? {
            END_OF_BLOCK => return Some(()),
            symbol @ 0..END_OF_BLOCK => out.push(&[symbol as u8])?,
            symbol => {
                let &(base, extra) = LENGTHS.get(usize::from(symbol - END_OF_BLOCK - 1))?;
                let len = usize::from(base) + bits.take(extra.into())? as usize;
                let &(base, extra) = DISTANCES.get(usize::from(distances.decode(bits)?))?;
                let distance = usize::from(base) + bits.take(extra.into())? as usize;
                out.repeat(len, distance)?;
            }
        }
    }
}

fn dynamic_codes(bits: &mut Bits) -> Option<(Code, Code)> {
    let literals = bits.take(5)? as usize + 257;
    let distances = bits.take(5)? as usize + 1;
    let coded = bits.take(4)? as usize + 4;
    if literals > 286 || distances > 30 {
        return None;
    }
    let mut lengths = [0; 19];
    for &symbol in &LENGTH_ORDER[..coded] {
        lengths[symbol] = bits.take(3)? as u8;
    }
    let code = Code::new(&lengths);
    let mut lengths = [0; 286 + 30];
    let lengths = &mut lengths[..literals + distances];
    let mut at = 0;
    while at < lengths.len() {
        let (value, count) = match code.decode(bits)? {
            16 => (lengths[at.checked_sub(1)?], bits.take(2)? + 3),
            17 => (0, bits.take(3)? + 3),
            18 => (0, bits.take(7)? + 11),
            length => (length as u8, 1),
        };
        let end = lengths.len().min(at + count as usize);
        lengths[at..end].fill(value);
        at = end;
    }
    Some((Code::new(&lengths[..literals]), Code::new(&lengths[literals..])))
}

pub fn inflate(input: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut bits = Bits { input, buffer: 0, count: 0 };
    let mut out = Output { bytes: out, len: 0 };
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => out.push(bits.stored_block()?)?,
            1 => compressed_block(&mut bits, &Code::new(&FIXED_LITERALS), &Code::new(&FIXED_DISTANCES), &mut out)?,
            2 => {
                let (literals, distances) = dynamic_codes(&mut bits)?;
                compressed_block(&mut bits, &literals, &distances, &mut out)?;
            }
            _ => return None,
        }
        if last {
            return Some(out.len);
        }
    }
}
