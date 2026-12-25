use ulib::Color::{self, *};
use ulib::keys::{DOWN, LEFT, RIGHT, UP};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub column: usize,
}

pub fn at(row: usize, column: usize) -> Place {
    Place { row, column }
}

impl Place {
    pub fn all(rows: usize, columns: usize) -> impl Iterator<Item = Self> {
        (0..rows * columns).map(move |index| at(index / columns, index % columns))
    }

    pub fn away(self, [down, across]: [isize; 2], size: [usize; 2]) -> Option<Self> {
        let row = self.row.checked_add_signed(down).filter(|&row| row < size[0])?;
        let column = self.column.checked_add_signed(across).filter(|&column| column < size[1])?;
        Some(at(row, column))
    }

    pub fn move_by_key(&mut self, key: u8, size: [usize; 2]) -> bool {
        let step = match key {
            UP => [-1, 0],
            DOWN => [1, 0],
            LEFT => [0, -1],
            RIGHT => [0, 1],
            _ => return false,
        };
        *self = self.away(step, size).unwrap_or(*self);
        true
    }
}

pub fn framed(character: u8, color: Color, is_cursor: bool) -> [(u8, Color); 3] {
    let [left, right] = if is_cursor { *b"[]" } else { *b"  " };
    [(left, color), (character, color), (right, color)]
}

pub const YOU: (u8, Color) = (b'X', Red);
pub const COMPUTER: (u8, Color) = (b'O', Yellow);
