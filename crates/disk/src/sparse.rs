use core::ops::Range;

pub const PAGE: usize = 4096;
const MAGIC: &[u8; 8] = b"SPARSE-1";
const INDEXES: usize = 16;

/// A disk image without its empty pages, as `tools/pack-image.py` writes it.
pub struct Packed<'a> {
    pages: usize,
    indexes: &'a [[u8; 4]],
    first_page: usize,
}

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    bytes.get(at..)?.first_chunk().map(|bytes| u32::from_le_bytes(*bytes) as usize)
}

impl<'a> Packed<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        bytes.starts_with(MAGIC).then_some(())?;
        let (pages, stored) = (number(bytes, 8)?, number(bytes, 12)?);
        let end = INDEXES.checked_add(stored.checked_mul(4)?)?;
        let indexes = bytes.get(INDEXES..end)?.as_chunks().0;
        let first_page = end.next_multiple_of(PAGE);
        let is_whole = first_page.checked_add(stored.checked_mul(PAGE)?)? <= bytes.len();
        let packed = Self { pages, indexes, first_page };
        (is_whole && packed.stored().all(|(index, _)| index < pages)).then_some(packed)
    }

    pub fn pages(&self) -> usize {
        self.pages
    }

    pub fn stored(&self) -> impl Iterator<Item = (usize, Range<usize>)> {
        let starts = (self.first_page..).step_by(PAGE);
        self.indexes.iter().zip(starts).map(|(&index, start)| (u32::from_le_bytes(index) as usize, start..start + PAGE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn packed(pages: u32, indexes: &[u32]) -> Vec<u8> {
        let mut bytes = MAGIC.to_vec();
        [pages, indexes.len() as u32].iter().chain(indexes).for_each(|number| bytes.extend(number.to_le_bytes()));
        bytes.resize(bytes.len().next_multiple_of(PAGE) + indexes.len() * PAGE, 0);
        bytes
    }

    #[test]
    fn stored_pages_have_their_places() {
        let bytes = packed(100, &[0, 7, 99]);
        let image = Packed::parse(&bytes).expect("an image");
        assert_eq!(image.pages(), 100);
        let stored: Vec<_> = image.stored().map(|(index, place)| (index, place.start)).collect();
        assert_eq!(stored, [(0, PAGE), (7, 2 * PAGE), (99, 3 * PAGE)]);
    }

    #[test]
    fn what_is_not_a_whole_image_is_refused() {
        assert!(Packed::parse(b"").is_none());
        assert!(Packed::parse(&[0; PAGE]).is_none());
        assert!(Packed::parse(&packed(7, &[7])).is_none(), "a page behind the end");
        let whole = packed(100, &[1, 2]);
        assert!(Packed::parse(&whole[..whole.len() - 1]).is_none(), "cut off");
        assert!(Packed::parse(&whole[..18]).is_none(), "without all of its indexes");
        assert!(Packed::parse(&[&MAGIC[..], &[0xFF; 8]].concat()).is_none(), "too many pages");
    }
}
