#[derive(Clone, Copy)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self { bytes: [0; N], len: 0 }
    }
}

impl<const N: usize> core::ops::Deref for Text<N> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl<const N: usize> Text<N> {
    pub const EMPTY: Self = Self { bytes: [0; N], len: 0 };

    pub fn cut(text: &[u8]) -> Self {
        let mut cut = Self::EMPTY;
        cut.add(text);
        cut
    }

    pub fn add(&mut self, text: &[u8]) {
        let len = text.len().min(N - self.len);
        self.bytes[self.len..self.len + len].copy_from_slice(&text[..len]);
        self.len += len;
    }

    pub fn lowercase(mut self) -> Self {
        self.bytes[..self.len].make_ascii_lowercase();
        self
    }
}

pub fn count(text: &[u8], wanted: impl Fn(u8) -> bool) -> usize {
    text.iter().take_while(|&&byte| wanted(byte)).count()
}

pub fn until(text: &[u8], stop: impl Fn(u8) -> bool) -> &[u8] {
    &text[..count(text, |byte| !stop(byte))]
}

pub fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

pub fn trim(text: &[u8]) -> &[u8] {
    trim_end(&text[count(text, is_blank)..])
}

pub fn trim_end(text: &[u8]) -> &[u8] {
    &text[..text.iter().rposition(|&byte| !is_blank(byte)).map_or(0, |at| at + 1)]
}

pub fn starts_with(text: &[u8], word: &[u8]) -> bool {
    text.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word))
}
