use crate::namespace::Name;

pub const ZERO: u8 = 0x00;
pub const ONE: u8 = 0x01;
pub const ALIAS: u8 = 0x06;
pub const NAME: u8 = 0x08;
pub const BYTE: u8 = 0x0A;
pub const WORD: u8 = 0x0B;
pub const DOUBLE_WORD: u8 = 0x0C;
pub const STRING: u8 = 0x0D;
pub const QUAD_WORD: u8 = 0x0E;
pub const SCOPE: u8 = 0x10;
pub const BUFFER: u8 = 0x11;
pub const PACKAGE: u8 = 0x12;
pub const METHOD: u8 = 0x14;
pub const TWO_NAMES: u8 = 0x2E;
pub const MANY_NAMES: u8 = 0x2F;
pub const EXTENDED: u8 = 0x5B;
pub const ONES: u8 = 0xFF;

/// A position in firmware bytecode. Every read is checked, because the lengths in it come from the firmware.
#[derive(Clone, Copy, Debug)]
pub struct Code<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
    pub end: usize,
}

impl<'a> Code<'a> {
    pub fn new(bytes: &'a [u8], at: usize, end: usize) -> Self {
        Self { bytes, at, end: end.min(bytes.len()) }
    }

    pub fn is_at_end(&self) -> bool {
        self.at >= self.end
    }

    pub fn peek(&self) -> Option<u8> {
        self.bytes[..self.end].get(self.at).copied()
    }

    pub fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    pub fn number(&mut self, len: usize) -> Option<u64> {
        (0..len).try_fold(0, |value, at| Some(value | u64::from(self.next()?) << (8 * at)))
    }

    /// Returns where the part ends. Its length counts from the length's own first byte.
    pub fn part_end(&mut self) -> Option<usize> {
        let start = self.at;
        let lead = self.next()?;
        let len = match usize::from(lead >> 6) {
            0 => usize::from(lead & 0x3F),
            more => usize::from(lead & 0x0F) | (self.number(more)? as usize) << 4,
        };
        Some(start + len)
    }

    pub fn until(&self, end: usize) -> Self {
        Self { end: end.min(self.end), ..*self }
    }

    pub fn name(&mut self) -> Option<Option<Name>> {
        while matches!(self.peek(), Some(b'\\' | b'^')) {
            self.at += 1;
        }
        let parts = match self.peek()? {
            ZERO => {
                self.at += 1;
                return Some(None);
            }
            TWO_NAMES => {
                self.at += 1;
                2
            }
            MANY_NAMES => {
                self.at += 1;
                usize::from(self.next()?)
            }
            _ => 1,
        };
        let names = self.bytes[..self.end].get(self.at..self.at + 4 * parts)?;
        self.at += names.len();
        Some(names.last_chunk().copied())
    }

    pub fn skip_data(&mut self) -> Option<()> {
        self.at += match self.next()? {
            ZERO | ONE | ONES => 0,
            BYTE => 1,
            WORD => 2,
            DOUBLE_WORD => 4,
            QUAD_WORD => 8,
            STRING => {
                while self.next().is_some_and(|byte| byte != 0) {}
                0
            }
            BUFFER | PACKAGE => {
                self.at = self.part_end()?;
                0
            }
            _ => return None,
        };
        Some(())
    }

    pub fn small_number(&mut self) -> Option<u64> {
        match self.next()? {
            ZERO => Some(0),
            ONE => Some(1),
            BYTE => self.number(1),
            WORD => self.number(2),
            DOUBLE_WORD => self.number(4),
            _ => None,
        }
    }
}

pub fn starts_name(byte: u8) -> bool {
    matches!(byte, b'A'..=b'Z' | b'_' | b'\\' | b'^' | TWO_NAMES | MANY_NAMES)
}
