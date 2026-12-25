#[derive(Clone, Copy)]
pub struct Title {
    bytes: [u8; Self::LONGEST],
    len: usize,
}

impl Title {
    const LONGEST: usize = 63;
    pub const EMPTY: Self = Self { bytes: [0; Self::LONGEST], len: 0 };

    pub fn new(text: &[u8]) -> Self {
        let text = text.split(|&byte| byte == 0).next().unwrap_or_default();
        let mut new = Self::EMPTY;
        new.len = text.len().min(Self::LONGEST);
        new.bytes[..new.len].copy_from_slice(&text[..new.len]);
        new
    }

    pub fn get(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}
