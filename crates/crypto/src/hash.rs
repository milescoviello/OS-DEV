#[derive(Clone)]
pub struct Blocks<const SIZE: usize> {
    pending: [u8; SIZE],
    filled: usize,
    total: u64,
}

impl<const SIZE: usize> Blocks<SIZE> {
    pub const fn new() -> Self {
        Self { pending: [0; SIZE], filled: 0, total: 0 }
    }

    pub fn update(&mut self, mut data: &[u8], mut block: impl FnMut(&[u8; SIZE])) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.filled > 0 {
            let take = data.len().min(SIZE - self.filled);
            self.pending[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled < SIZE {
                return;
            }
            block(&self.pending);
        }
        let (blocks, rest) = data.as_chunks::<SIZE>();
        blocks.iter().for_each(&mut block);
        self.pending[..rest.len()].copy_from_slice(rest);
        self.filled = rest.len();
    }

    pub fn finish(mut self, length_field: usize, mut block: impl FnMut(&[u8; SIZE])) {
        let bits = self.total.wrapping_mul(8);
        self.pending[self.filled] = 0x80;
        self.pending[self.filled + 1..].fill(0);
        if self.filled + 1 > SIZE - length_field {
            block(&self.pending);
            self.pending.fill(0);
        }
        self.pending[SIZE - 8..].copy_from_slice(&bits.to_be_bytes());
        block(&self.pending);
    }
}
