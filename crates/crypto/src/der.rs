pub const INTEGER: u8 = 0x02;
pub const SEQUENCE: u8 = 0x30;

#[derive(Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn length(&mut self, max_bytes: usize) -> Option<usize> {
        match self.byte()? {
            short @ 0..0x80 => Some(short.into()),
            long => {
                let count = Some(usize::from(long & 0x7F)).filter(|count| (1..=max_bytes).contains(count))?;
                let bytes = self.take(count)?;
                Some(bytes.iter().fold(0, |len, &byte| len << 8 | usize::from(byte)))
            }
        }
    }

    pub fn any(&mut self) -> Option<(u8, &'a [u8])> {
        let tag = self.byte()?;
        let len = self.length(4)?;
        Some((tag, self.take(len)?))
    }

    pub fn value(&mut self, tag: u8, max_length_bytes: usize) -> Option<&'a [u8]> {
        if self.byte()? != tag {
            return None;
        }
        let len = self.length(max_length_bytes)?;
        self.take(len)
    }
}

pub fn without_leading_zeros(integer: &[u8]) -> &[u8] {
    let zeros = integer.iter().take_while(|&&byte| byte == 0).count();
    &integer[zeros.min(integer.len().saturating_sub(1))..]
}
