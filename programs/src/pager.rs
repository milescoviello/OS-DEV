use ulib::keys::{DOWN, LEFT, RIGHT, UP};

pub struct Pager {
    pub top: usize,
    pub rows: usize,
}

impl Pager {
    pub const fn new(rows: usize) -> Self {
        Self { top: 0, rows }
    }

    pub fn press(&mut self, key: u8, lines: usize) -> bool {
        let last = lines.saturating_sub(1);
        self.top = match key {
            UP => self.top.saturating_sub(1),
            DOWN => (self.top + 1).min(last),
            LEFT => self.top.saturating_sub(self.rows),
            RIGHT => (self.top + self.rows).min(last),
            _ => return false,
        };
        true
    }

    pub fn shown(&self) -> core::ops::Range<usize> {
        self.top..self.top + self.rows
    }
}
