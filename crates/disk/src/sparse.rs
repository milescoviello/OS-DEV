use core::ops::Range;

pub const PAGE: usize = 4096;
const MAGIC: &[u8; 8] = b"SPARSE-1";
const INDEXES: usize = 16;
const TABLE_MAGIC: &[u8; 8] = b"MAPPED-1";
pub const TABLE_HEADER: usize = 24;
pub const TABLE_ENTRY: usize = 8;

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

/// A kernel that starts another one leaves this behind, because the pages that were filled since the start are anywhere
/// in memory.
pub struct Table<'a> {
    pages: usize,
    image: u64,
    entries: &'a [[u8; TABLE_ENTRY]],
}

impl<'a> Table<'a> {
    pub fn header(pages: usize, stored: usize, image: u64) -> [u8; TABLE_HEADER] {
        let mut header = [0; TABLE_HEADER];
        header[..8].copy_from_slice(TABLE_MAGIC);
        header[8..12].copy_from_slice(&(pages as u32).to_le_bytes());
        header[12..16].copy_from_slice(&(stored as u32).to_le_bytes());
        header[16..].copy_from_slice(&image.to_le_bytes());
        header
    }

    pub fn entry(index: usize, frame: u32) -> [u8; TABLE_ENTRY] {
        (u64::from(frame) << 32 | index as u64).to_le_bytes()
    }

    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        bytes.starts_with(TABLE_MAGIC).then_some(())?;
        let (pages, stored) = (number(bytes, 8)?, number(bytes, 12)?);
        let image = u64::from_le_bytes(*bytes.get(16..)?.first_chunk()?);
        let end = TABLE_HEADER.checked_add(stored.checked_mul(TABLE_ENTRY)?)?;
        let table = Self { pages, image, entries: bytes.get(TABLE_HEADER..end)?.as_chunks().0 };
        let is_right = table.entries().all(|(index, _)| index < pages);
        is_right.then_some(table)
    }

    pub fn pages(&self) -> usize {
        self.pages
    }

    pub fn image(&self) -> u64 {
        self.image
    }

    pub fn entries(&self) -> impl Iterator<Item = (usize, u32)> {
        self.entries.iter().map(|entry| {
            let entry = u64::from_le_bytes(*entry);
            (entry as u32 as usize, (entry >> 32) as u32)
        })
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
    fn a_table_tells_the_next_kernel_where_the_pages_are() {
        let entries = [(0, 5), (9, u32::MAX)];
        let mut bytes = Table::header(10, entries.len(), 0x1_2345_6000).to_vec();
        entries.iter().for_each(|&(index, frame)| bytes.extend(Table::entry(index, frame)));
        bytes.resize(bytes.len() + 64, 0);
        let table = Table::parse(&bytes).expect("a table");
        assert_eq!((table.pages(), table.image()), (10, 0x1_2345_6000));
        assert!(table.entries().eq(entries));
        assert!(Table::parse(&bytes[..TABLE_HEADER + 15]).is_none(), "cut off");
        assert!(Table::parse(&packed(10, &[0])).is_none(), "an image");
        bytes[8] = 9;
        assert!(Table::parse(&bytes).is_none(), "a page behind the end");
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
