use core::fmt::{self, Write};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Text<const MOST: usize> {
    bytes: [u8; MOST],
    len: usize,
}

pub type Line = Text<96>;
pub type Path = Text<255>;

impl<const MOST: usize> Text<MOST> {
    pub const EMPTY: Self = Self { bytes: [0; MOST], len: 0 };

    pub fn new(text: &[u8]) -> Self {
        let mut new = Self::EMPTY;
        new.add(text);
        new
    }

    pub fn join(parts: &[&[u8]]) -> Self {
        let mut new = Self::EMPTY;
        parts.iter().for_each(|part| new.add(part));
        new
    }

    pub fn format(arguments: fmt::Arguments) -> Self {
        let mut new = Self::EMPTY;
        new.add_formatted(arguments);
        new
    }

    pub fn add_formatted(&mut self, arguments: fmt::Arguments) {
        let _ = self.write_fmt(arguments);
    }

    pub fn add(&mut self, text: &[u8]) {
        let len = text.len().min(MOST - self.len);
        self.bytes[self.len..][..len].copy_from_slice(&text[..len]);
        self.len += len;
    }

    pub fn remove_last(&mut self) {
        self.len = self.len.saturating_sub(1);
    }

    pub fn get(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<const MOST: usize> Write for Text<MOST> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.add(text.as_bytes());
        Ok(())
    }
}
