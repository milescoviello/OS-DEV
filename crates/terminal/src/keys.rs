pub const UP: u8 = 0x11;
pub const DOWN: u8 = 0x12;
pub const LEFT: u8 = 0x13;
pub const RIGHT: u8 = 0x14;
pub const PAGE_UP: u8 = 0x15;
pub const PAGE_DOWN: u8 = 0x16;
const WITH_CONTROL: u8 = 0x80;
pub const INTERRUPT: u8 = WITH_CONTROL + 3;

const MOST_TYPED: usize = 127;
pub const MOST_PASTED: usize = 2047;
const PASTE_STARTS: &[u8] = b"\x1b[200~";
const PASTE_ENDS: &[u8] = b"\x1b[201~";

/// What was pasted comes before what is typed, so typing cannot land in the middle of it.
pub struct Keys {
    pasted: [u8; MOST_PASTED],
    pasted_len: usize,
    pasted_at: usize,
    typed: [u8; MOST_TYPED],
    typed_len: usize,
    typed_at: usize,
}

impl Default for Keys {
    fn default() -> Self {
        Self::new()
    }
}

impl Keys {
    pub const fn new() -> Self {
        Self {
            pasted: [0; MOST_PASTED],
            pasted_len: 0,
            pasted_at: 0,
            typed: [0; MOST_TYPED],
            typed_len: 0,
            typed_at: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.pasted_len - self.pasted_at + self.typed_len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&mut self, key: u8) {
        if self.typed_len < MOST_TYPED {
            self.typed[(self.typed_at + self.typed_len) % MOST_TYPED] = key;
            self.typed_len += 1;
        }
    }

    pub fn take(&mut self) -> Option<u8> {
        if self.pasted_at < self.pasted_len {
            self.pasted_at += 1;
            return Some(self.pasted[self.pasted_at - 1]);
        }
        self.typed_len = self.typed_len.checked_sub(1)?;
        let key = self.typed[self.typed_at];
        self.typed_at = (self.typed_at + 1) % MOST_TYPED;
        Some(key)
    }

    pub fn forget_typed(&mut self) {
        self.typed_len = 0;
    }

    pub fn paste(&mut self, text: &[u8], is_marked: bool) {
        let (start, end) = if is_marked { (PASTE_STARTS, PASTE_ENDS) } else { (&[][..], &[][..]) };
        let text = &text[..text.len().min(MOST_PASTED - start.len() - end.len())];
        (self.pasted_at, self.pasted_len) = (0, 0);
        for part in [start, text, end] {
            self.pasted[self.pasted_len..self.pasted_len + part.len()].copy_from_slice(part);
            self.pasted_len += part.len();
        }
    }
}

pub fn sequence_of(key: u8) -> Option<&'static [u8]> {
    Some(match key {
        UP => b"\x1b[A",
        DOWN => b"\x1b[B",
        LEFT => b"\x1b[D",
        RIGHT => b"\x1b[C",
        PAGE_UP => b"\x1b[5~",
        PAGE_DOWN => b"\x1b[6~",
        _ => return None,
    })
}

/// Control and a letter arrive with the top bit set, because the plain codes below 32 are the arrow keys here.
pub fn without_control_mark(key: u8) -> Option<u8> {
    match key {
        0x81..=0x9A => Some(key - WITH_CONTROL),
        _ => Some(key).filter(u8::is_ascii),
    }
}
