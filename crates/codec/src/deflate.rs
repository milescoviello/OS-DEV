use crate::{DISTANCES, END_OF_BLOCK, LENGTHS};

const WINDOW: usize = 32_768;
const HASH_BITS: u32 = 15;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const MAX_CHAIN: usize = 128;
const NONE: u32 = u32::MAX;

/// Where each three-byte hash was last seen. 256 KiB, so callers that run when memory is short keep one ready.
pub struct Matcher {
    head: [u32; 1 << HASH_BITS],
    previous: [u32; WINDOW],
}

fn hash(bytes: &[u8]) -> Option<usize> {
    let &[a, b, c] = bytes.first_chunk::<MIN_MATCH>()?;
    let mixed = u32::from(a) << 10 ^ u32::from(b) << 5 ^ u32::from(c);
    Some((mixed.wrapping_mul(2_654_435_761) >> (32 - HASH_BITS)) as usize)
}

impl Matcher {
    pub const fn new() -> Self {
        Self { head: [NONE; 1 << HASH_BITS], previous: [NONE; WINDOW] }
    }

    fn insert(&mut self, input: &[u8], at: usize) {
        if let Some(hash) = hash(&input[at..]) {
            self.previous[at % WINDOW] = self.head[hash];
            self.head[hash] = at as u32;
        }
    }

    fn longest(&self, input: &[u8], at: usize) -> (usize, usize) {
        let (mut best, mut best_distance) = (0, 0);
        let Some(hash) = hash(&input[at..]) else { return (0, 0) };
        let limit = (input.len() - at).min(MAX_MATCH);
        let mut candidate = self.head[hash];
        for _ in 0..MAX_CHAIN {
            let from = candidate as usize;
            if candidate == NONE || from >= at || at - from > WINDOW {
                break;
            }
            if input[from + best] == input[at + best] {
                let pairs = input[from..].iter().zip(&input[at..at + limit]);
                let len = pairs.take_while(|(a, b)| a == b).count();
                if len > best {
                    (best, best_distance) = (len, at - from);
                    if len >= limit {
                        break;
                    }
                }
            }
            candidate = self.previous[from % WINDOW];
        }
        (best, best_distance)
    }
}

impl Default for Matcher {
    fn default() -> Self {
        Self::new()
    }
}

struct Bits<'a> {
    out: &'a mut [u8],
    len: usize,
    buffer: u32,
    count: u32,
}

impl Bits<'_> {
    fn put(&mut self, value: u32, count: u32) -> Option<()> {
        self.buffer |= value << self.count;
        self.count += count;
        while self.count >= 8 {
            *self.out.get_mut(self.len)? = self.buffer as u8;
            self.len += 1;
            self.buffer >>= 8;
            self.count -= 8;
        }
        Some(())
    }

    fn put_code(&mut self, code: u32, count: u32) -> Option<()> {
        self.put(code.reverse_bits() >> (32 - count), count)
    }

    fn put_symbol(&mut self, symbol: u16) -> Option<()> {
        let symbol = u32::from(symbol);
        match symbol {
            0..144 => self.put_code(0x30 + symbol, 8),
            144..256 => self.put_code(0x190 + symbol - 144, 9),
            256..280 => self.put_code(symbol - 256, 7),
            _ => self.put_code(0xC0 + symbol - 280, 8),
        }
    }

    fn put_match(&mut self, len: usize, distance: usize) -> Option<()> {
        let symbol = LENGTHS.iter().rposition(|&(base, _)| usize::from(base) <= len)?;
        let (base, extra) = LENGTHS[symbol];
        self.put_symbol(END_OF_BLOCK + 1 + symbol as u16)?;
        self.put(len as u32 - u32::from(base), extra.into())?;
        let symbol = DISTANCES.iter().rposition(|&(base, _)| usize::from(base) <= distance)?;
        let (base, extra) = DISTANCES[symbol];
        self.put_code(symbol as u32, 5)?;
        self.put(distance as u32 - u32::from(base), extra.into())
    }
}

pub fn deflate(matcher: &mut Matcher, input: &[u8], out: &mut [u8]) -> Option<usize> {
    const LAST_FIXED_BLOCK: u32 = 0b011;
    matcher.head.fill(NONE);
    let mut bits = Bits { out, len: 0, buffer: 0, count: 0 };
    bits.put(LAST_FIXED_BLOCK, 3)?;
    let mut at = 0;
    while at < input.len() {
        let (len, distance) = matcher.longest(input, at);
        let used = if len >= MIN_MATCH {
            bits.put_match(len, distance)?;
            len
        } else {
            bits.put_symbol(input[at].into())?;
            1
        };
        (at..at + used).for_each(|at| matcher.insert(input, at));
        at += used;
    }
    bits.put_symbol(END_OF_BLOCK)?;
    let padding = bits.count.next_multiple_of(8) - bits.count;
    bits.put(0, padding)?;
    Some(bits.len)
}
