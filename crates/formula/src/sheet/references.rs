use alloc::vec::Vec;

use super::{COLUMNS, LONGEST, ROWS};
use crate::cursor::Cursor;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub column: usize,
}

struct Reference {
    column: i32,
    row: i32,
    is_column_fixed: bool,
    is_row_fixed: bool,
}

impl Reference {
    fn read(cursor: &mut Cursor) -> Option<Self> {
        let start = cursor.place();
        let reference = Self::try_read(cursor);
        if reference.is_none() {
            cursor.return_to(start);
        }
        reference
    }

    fn try_read(cursor: &mut Cursor) -> Option<Self> {
        let is_column_fixed = cursor.eat(b"$");
        let letter = *cursor.word(1, |byte| byte.is_ascii_alphabetic()).first()?;
        let is_row_fixed = cursor.eat(b"$");
        let row = cursor.whole_number()?.wrapping_sub(1);
        let column = i32::from(letter.to_ascii_uppercase() - b'A');
        let is_word = cursor.peek().is_some_and(|byte| byte.is_ascii_alphabetic());
        (!is_word).then_some(Self { column, row, is_column_fixed, is_row_fixed })
    }

    fn place(&self) -> Option<Place> {
        let row = usize::try_from(self.row).ok().filter(|&row| row < ROWS)?;
        Some(Place { row, column: self.column as usize })
    }
}

impl Place {
    pub fn all() -> impl Iterator<Item = Self> {
        (0..ROWS * COLUMNS).map(Self::of_index)
    }

    pub(super) fn of_index(index: usize) -> Self {
        Self { row: index / COLUMNS, column: index % COLUMNS }
    }

    pub(super) fn index(self) -> usize {
        self.row * COLUMNS + self.column
    }

    pub(super) fn read(cursor: &mut Cursor) -> Option<Self> {
        let start = cursor.place();
        let place = Reference::read(cursor).and_then(|reference| reference.place());
        if place.is_none() {
            cursor.return_to(start);
        }
        place
    }

    pub fn parse(text: &[u8]) -> Option<Self> {
        Area::parse(text).filter(|area| area.first == area.last && !text.contains(&b':')).map(|area| area.first)
    }

    pub fn moved(self, rows: i32, columns: i32) -> Self {
        let moved = |at: usize, by: i32, count: usize| at.saturating_add_signed(by as isize).min(count - 1);
        Self { row: moved(self.row, rows, ROWS), column: moved(self.column, columns, COLUMNS) }
    }
}

impl core::fmt::Display for Place {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(out, "{}{}", char::from(b'A' + self.column as u8), self.row + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub first: Place,
    pub last: Place,
}

impl Area {
    pub(super) fn between(a: Place, b: Place) -> Self {
        Self {
            first: Place { row: a.row.min(b.row), column: a.column.min(b.column) },
            last: Place { row: a.row.max(b.row), column: a.column.max(b.column) },
        }
    }

    pub(super) fn size(self) -> [usize; 2] {
        [self.last.row - self.first.row + 1, self.last.column - self.first.column + 1]
    }

    pub fn places(self) -> impl Iterator<Item = Place> {
        let columns = self.first.column..=self.last.column;
        (self.first.row..=self.last.row).flat_map(move |row| columns.clone().map(move |column| Place { row, column }))
    }

    pub fn parse(text: &[u8]) -> Option<Self> {
        let plain = |text: &[u8]| {
            let mut cursor = Cursor::new(text.trim_ascii());
            Place::read(&mut cursor).filter(|_| cursor.peek().is_none() && !text.contains(&b'$'))
        };
        let mut ends = text.splitn(2, |&byte| byte == b':');
        let first = plain(ends.next()?)?;
        Some(Self::between(first, ends.next().map_or(Some(first), plain)?))
    }
}

fn copy_number(cursor: &mut Cursor, out: &mut Vec<u8>) {
    out.extend_from_slice(cursor.word(usize::MAX, |byte| byte.is_ascii_digit() || byte == b'.'));
    let has_exponent = match cursor.rest() {
        [b'e' | b'E', b'+' | b'-', digit, ..] | [b'e' | b'E', digit, ..] => digit.is_ascii_digit(),
        _ => false,
    };
    if has_exponent {
        out.extend_from_slice(cursor.word(2, |_| true));
        out.extend_from_slice(cursor.word(usize::MAX, |byte| byte.is_ascii_digit()));
    }
}

pub fn shifted(text: &[u8], rows: i32, columns: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(LONGEST);
    let mut cursor = Cursor::new(text);
    while let Some(byte) = cursor.peek() {
        let start = cursor.place();
        if let Some(reference) = Reference::read(&mut cursor) {
            let is_fixed = reference.is_column_fixed || reference.is_row_fixed;
            if cursor.peek() != Some(b'(') && (!is_fixed || reference.place().is_some()) {
                write_moved(&reference, rows, columns, &mut out);
                continue;
            }
            cursor.return_to(start);
        }
        let is_number = matches!(cursor.rest(), [b'.', b'0'..=b'9', ..] | [b'0'..=b'9', ..]);
        if is_number {
            copy_number(&mut cursor, &mut out);
        } else if byte.is_ascii_alphabetic() {
            out.extend_from_slice(cursor.word(usize::MAX, |byte| byte.is_ascii_alphanumeric()));
        } else {
            out.extend_from_slice(cursor.word(1, |_| true));
        }
    }
    out.truncate(LONGEST);
    out
}

fn write_moved(reference: &Reference, rows: i32, columns: i32, out: &mut Vec<u8>) {
    let moved = |at: i32, by: i32, count: usize| at.wrapping_add(by).clamp(0, count as i32 - 1);
    if reference.is_column_fixed {
        out.push(b'$');
    }
    let columns = if reference.is_column_fixed { 0 } else { columns };
    out.push(b'A' + moved(reference.column, columns, COLUMNS) as u8);
    if reference.is_row_fixed {
        out.push(b'$');
    }
    let rows = if reference.is_row_fixed { 0 } else { rows };
    out.extend_from_slice(&number::to_text(f64::from(moved(reference.row, rows, ROWS) + 1)));
}
