use alloc::vec::Vec;

/// The fields of a message in their order, all with the low byte first.
#[derive(Default)]
pub struct Bytes(pub Vec<u8>);

impl Bytes {
    pub fn u8(mut self, value: u8) -> Self {
        self.0.push(value);
        self
    }

    pub fn u16(self, value: u16) -> Self {
        self.all(&value.to_le_bytes())
    }

    pub fn u32(self, value: u32) -> Self {
        self.all(&value.to_le_bytes())
    }

    pub fn all(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self
    }

    pub fn zeros(mut self, count: usize) -> Self {
        self.0.resize(self.0.len() + count, 0);
        self
    }
}
