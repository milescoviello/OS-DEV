use alloc::collections::VecDeque;

/// Grows with what is in it: most connections carry a few hundred bytes, and room for all of them would take 16 MB.
pub struct Ring<const ROOM: usize>(VecDeque<u8>);

impl<const ROOM: usize> Ring<ROOM> {
    pub const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn room(&self) -> usize {
        ROOM - self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn put(&mut self, bytes: &[u8]) -> usize {
        let len = bytes.len().min(self.room());
        if self.0.try_reserve(len).is_err() {
            return 0;
        }
        self.0.extend(&bytes[..len]);
        len
    }

    pub fn look(&self, out: &mut [u8]) -> usize {
        let len = out.len().min(self.len());
        let (first, second) = self.0.as_slices();
        let (start, rest) = out[..len].split_at_mut(first.len().min(len));
        start.copy_from_slice(&first[..start.len()]);
        rest.copy_from_slice(&second[..rest.len()]);
        len
    }

    pub fn take(&mut self, out: &mut [u8]) -> usize {
        let len = self.look(out);
        self.skip(len);
        len
    }

    pub fn take_line(&mut self, out: &mut [u8]) -> usize {
        let most = out.len().min(self.len());
        let end = self.0.iter().take(most).position(|&byte| byte == b'\n').map_or(most, |at| at + 1);
        self.take(&mut out[..end])
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn copy_to(&self, to: &mut Self, most: usize) -> usize {
        let len = most.min(self.len()).min(to.room());
        if to.0.try_reserve(len).is_err() {
            return 0;
        }
        to.0.extend(self.0.iter().take(len));
        len
    }

    pub fn skip(&mut self, len: usize) {
        self.0.drain(..len);
    }
}
