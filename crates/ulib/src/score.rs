use core::fmt::Write;

use crate::files;

pub struct Score {
    file: &'static str,
    pub best: u32,
}

impl Score {
    pub fn load(file: &'static str) -> Self {
        Self::load_or(file, 0)
    }

    pub fn load_or(file: &'static str, default: u32) -> Self {
        let mut text = [0; 15];
        let digits = files::read(file, &mut text).unwrap_or_default();
        let digits = digits.iter().map_while(|byte| char::from(*byte).to_digit(10));
        let number = digits
            .fold(None, |number: Option<u32>, digit| Some(number.unwrap_or(0).wrapping_mul(10).wrapping_add(digit)));
        Self { file, best: number.unwrap_or(default) }
    }

    pub fn save(&self) {
        let mut text = Text::<12>::default();
        let _ = write!(text, "{}", self.best);
        files::write(self.file, text.bytes());
    }

    pub fn raise_to(&mut self, score: u32) -> bool {
        let is_better = score > self.best;
        if is_better {
            self.best = score;
            self.save();
        }
        is_better
    }

    /// For games where less is better. Zero means that nobody has played yet.
    pub fn lower_to(&mut self, score: u32) {
        if self.best == 0 || score < self.best {
            self.best = score;
            self.save();
        }
    }
}

pub struct Text<const ROOM: usize> {
    bytes: [u8; ROOM],
    len: usize,
}

impl<const ROOM: usize> Default for Text<ROOM> {
    fn default() -> Self {
        Self { bytes: [0; ROOM], len: 0 }
    }
}

impl<const ROOM: usize> Text<ROOM> {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl<const ROOM: usize> Write for Text<ROOM> {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let room = &mut self.bytes[self.len..];
        let len = text.len().min(room.len());
        room[..len].copy_from_slice(&text.as_bytes()[..len]);
        self.len += len;
        if len == text.len() { Ok(()) } else { Err(core::fmt::Error) }
    }
}
