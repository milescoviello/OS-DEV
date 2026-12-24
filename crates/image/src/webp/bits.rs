pub struct Bits<'a> {
    data: &'a [u8],
    buffer: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, buffer: 0, count: 0 }
    }

    fn fill(&mut self) {
        while self.count <= 56
            && let Some(&byte) = self.data.split_off_first()
        {
            self.buffer |= u64::from(byte) << self.count;
            self.count += 8;
        }
    }

    pub fn peek(&mut self) -> (u64, u32) {
        self.fill();
        (self.buffer, self.count)
    }

    pub fn number(&mut self, size: u32) -> Option<u32> {
        self.fill();
        let value = self.buffer & ((1 << size) - 1);
        self.count = self.count.checked_sub(size)?;
        self.buffer >>= size;
        Some(value as u32)
    }

    pub fn flag(&mut self) -> Option<bool> {
        Some(self.number(1)? != 0)
    }
}
