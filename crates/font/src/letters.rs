use crate::{HEIGHT, WIDTH};

const FIRST: u8 = b' ';
const COUNT: usize = 95;
const HEADER: usize = 5;

pub struct Letters {
    data: &'static [u8],
    starts: [u16; COUNT],
}

pub struct Letter {
    pub advance: i32,
    pub place: [i32; 2],
    pub width: usize,
    pub coverage: &'static [u8],
}

pub static USUAL: Letters = Letters::new(include_bytes!("../letters/usual.bin"));
pub static STRONG: Letters = Letters::new(include_bytes!("../letters/strong.bin"));
pub static SMALL: Letters = Letters::new(include_bytes!("../letters/small.bin"));

pub type Cell = [[u8; WIDTH]; HEIGHT];

static CELLS: &[u8] = include_bytes!("../letters/cells.bin");
static SIGNS: &[u8] = include_bytes!("../letters/signs.bin");
const SIGN_BYTES: &[u8; 19] = b"\xA4\xA5\xA6\xAA\xAB\xAC\xAD\xAE\xAF\xB0\xB3\xB4\xB5\xB6\xB7\xB8\xB9\xCF\xD0";

impl Letters {
    const fn new(data: &'static [u8]) -> Self {
        let mut starts = [0; COUNT];
        let (mut index, mut start) = (0, 1);
        while index < COUNT {
            starts[index] = start as u16;
            start += HEADER + data[start + 3] as usize * data[start + 4] as usize;
            index += 1;
        }
        assert!(start == data.len());
        Self { data, starts }
    }

    pub fn height(&self) -> i32 {
        self.data[0].into()
    }

    pub fn letter(&self, character: u8) -> Letter {
        let index = usize::from(character.wrapping_sub(FIRST));
        let start = usize::from(self.starts[if index < COUNT { index } else { usize::from(b'.' - FIRST) }]);
        let [advance, left, top, width, height] = self.data[start..start + HEADER] else { unreachable!() };
        let width = usize::from(width);
        Letter {
            advance: advance.into(),
            place: [left.cast_signed().into(), top.into()],
            width,
            coverage: &self.data[start + HEADER..][..width * usize::from(height)],
        }
    }

    pub fn width(&self, text: &[u8]) -> i32 {
        text.iter().map(|&character| self.letter(character).advance).sum()
    }

    pub fn fitting<'a>(&self, text: &'a [u8], width: i32) -> (&'a [u8], bool) {
        if self.width(text) <= width {
            return (text, false);
        }
        let mut left = width - self.width(b"...");
        let is_inside = |character: &&u8| {
            left -= self.letter(**character).advance;
            left >= 0
        };
        (&text[..text.iter().take_while(is_inside).count()], true)
    }
}

pub fn cell(character: u8) -> Option<&'static Cell> {
    let (index, cells) = match SIGN_BYTES.iter().position(|&sign| sign == character) {
        Some(index) => (index, SIGNS),
        None => (usize::from(character.wrapping_sub(FIRST)), CELLS),
    };
    cells.as_chunks::<WIDTH>().0.as_chunks::<HEIGHT>().0.get(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_have_their_places() {
        let (narrow, wide) = (USUAL.letter(b'i'), USUAL.letter(b'W'));
        assert!(narrow.advance < wide.advance && wide.width * 14 >= wide.coverage.len());
        assert_eq!(USUAL.letter(b' ').coverage.len(), 0);
        assert_eq!(USUAL.width(b"iW"), narrow.advance + wide.advance);
        assert!(cell(b'M').is_some_and(|cell| cell.as_flattened().contains(&255)) && cell(0x80).is_none());
    }

    #[test]
    fn a_text_is_cut_where_dots_still_fit() {
        let text = b"a title that is too long";
        let (start, is_cut) = STRONG.fitting(text, 100);
        assert!(is_cut && text.starts_with(start) && STRONG.width(start) + STRONG.width(b"...") <= 100);
        assert_eq!(STRONG.fitting(text, 1000), (&text[..], false));
    }
}
