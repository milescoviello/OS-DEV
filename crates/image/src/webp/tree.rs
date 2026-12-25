use alloc::vec::Vec;

use super::bits::Bits;
use crate::zeroed;

const LONGEST: usize = 15;
const TABLE_BITS: u32 = 12;
const LENGTH_ORDER: [u8; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

#[derive(Clone, Copy, Default)]
struct Entry {
    symbol: u16,
    len: u8,
}

pub struct Tree {
    only: Option<u16>,
    longest: u32,
    table: Vec<Entry>,
    first: [u32; LONGEST + 1],
    long: [Vec<u16>; LONGEST - TABLE_BITS as usize],
}

fn reversed(code: u32, len: u32) -> usize {
    if len == 0 { 0 } else { (code << (32 - len)).reverse_bits() as usize }
}

impl Tree {
    fn new(lengths: &[u8]) -> Option<Self> {
        let mut counts = [0; LONGEST + 1];
        for &len in lengths.iter().filter(|&&len| len > 0) {
            counts[usize::from(len)] += 1;
        }
        let mut tree =
            Self { only: None, longest: 0, table: Vec::new(), first: [0; LONGEST + 1], long: Default::default() };
        match counts.iter().sum() {
            0 => return Some(tree),
            1 => tree.only = lengths.iter().position(|&len| len > 0).map(|symbol| symbol as u16),
            _ => {}
        }
        if tree.only.is_some() {
            return Some(tree);
        }
        for len in 1..=LONGEST {
            tree.first[len] = (tree.first[len - 1] + counts[len - 1]) << 1;
            if counts[len] > 0 {
                tree.longest = len as u32;
            }
        }
        tree.table = zeroed(1 << tree.longest.min(TABLE_BITS))?;
        let mut next = tree.first;
        for (symbol, &len) in lengths.iter().enumerate().filter(|&(_, &len)| len > 0) {
            let (symbol, bits) = (symbol as u16, u32::from(len));
            if bits > TABLE_BITS {
                let long = &mut tree.long[(bits - TABLE_BITS) as usize - 1];
                long.try_reserve(1).ok()?;
                long.push(symbol);
                continue;
            }
            let code = &mut next[usize::from(len)];
            for entry in tree.table.iter_mut().skip(reversed(*code, bits)).step_by(1 << bits) {
                *entry = Entry { symbol, len };
            }
            *code += 1;
        }
        Some(tree)
    }

    pub fn read(bits: &mut Bits, lengths: &mut [u8]) -> Option<Self> {
        lengths.fill(0);
        if bits.flag()? {
            let two = bits.flag()?;
            let size = if bits.flag()? { 8 } else { 1 };
            let first = bits.number(size)? as usize;
            *lengths.get_mut(first)? = 1;
            if two {
                let second = bits.number(8)? as usize;
                if second == first {
                    return None;
                }
                *lengths.get_mut(second)? = 1;
            }
            return Self::new(lengths);
        }
        let mut length_lengths = [0; LENGTH_ORDER.len()];
        let count = bits.number(4)? as usize + 4;
        for &at in &LENGTH_ORDER[..count] {
            length_lengths[usize::from(at)] = bits.number(3)? as u8;
        }
        let length_tree = Self::new(&length_lengths)?;
        let mut left = lengths.len();
        if bits.flag()? {
            let size = 2 + 2 * bits.number(3)?;
            left = 2 + bits.number(size)? as usize;
        }
        let (mut at, mut last) = (0, 8);
        while at < lengths.len() && left > 0 {
            left -= 1;
            let (len, repeat) = match length_tree.symbol(bits)? {
                len @ 0..=15 => {
                    if len > 0 {
                        last = len as u8;
                    }
                    (len as u8, 1)
                }
                16 => (last, 3 + bits.number(2)? as usize),
                17 => (0, 3 + bits.number(3)? as usize),
                _ => (0, 11 + bits.number(7)? as usize),
            };
            let end = lengths.len().min(at + repeat);
            lengths[at..end].fill(len);
            at = end;
        }
        Self::new(lengths)
    }

    pub fn symbol(&self, bits: &mut Bits) -> Option<u16> {
        if self.only.is_some() {
            return self.only;
        }
        let (buffer, available) = bits.peek();
        let entry = *self.table.get(buffer as usize & self.table.len().wrapping_sub(1))?;
        if entry.len > 0 && u32::from(entry.len) <= available {
            bits.number(u32::from(entry.len))?;
            return Some(entry.symbol);
        }
        let mut code = 0;
        for len in 1..=self.longest {
            code = code << 1 | bits.number(1)?;
            if len <= TABLE_BITS {
                let entry = self.table[reversed(code, len)];
                if u32::from(entry.len) == len {
                    return Some(entry.symbol);
                }
            } else {
                let at = code.checked_sub(self.first[len as usize]);
                let long = &self.long[(len - TABLE_BITS) as usize - 1];
                if let Some(&symbol) = at.and_then(|at| long.get(at as usize)) {
                    return Some(symbol);
                }
            }
        }
        None
    }
}
