use crate::Error;

pub struct Message<const SIZE: usize> {
    bytes: [u8; SIZE],
    len: usize,
    overflow: bool,
}

impl<const SIZE: usize> Message<SIZE> {
    pub fn new() -> Self {
        Self { bytes: [0; SIZE], len: 0, overflow: false }
    }

    pub fn put(&mut self, bytes: &[u8]) -> &mut Self {
        match self.bytes.get_mut(self.len..self.len + bytes.len()) {
            Some(room) => {
                room.copy_from_slice(bytes);
                self.len += bytes.len();
            }
            None => self.overflow = true,
        }
        self
    }

    pub fn sized<const WIDTH: usize>(&mut self, content: impl FnOnce(&mut Self) -> &mut Self) -> &mut Self {
        let at = self.len;
        self.put(&[0; WIDTH]);
        content(self);
        let len = (self.len.saturating_sub(at + WIDTH) as u64).to_be_bytes();
        if !self.overflow {
            self.bytes[at..at + WIDTH].copy_from_slice(&len[8 - WIDTH..]);
        }
        self
    }

    pub fn finish(&self) -> Result<&[u8], Error> {
        if self.overflow { Err(Error::Failed) } else { Ok(&self.bytes[..self.len]) }
    }
}
