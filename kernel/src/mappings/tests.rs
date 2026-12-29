use crate::files::open_path::OpenPath;
use alloc::sync::Arc;
use std::collections::BTreeMap;

use testkit::Rng;

use super::*;
use crate::files::Path;

const LAST: u64 = 64;

fn at(page: u64) -> u64 {
    AREA.start + page * PAGE
}

fn pages(range: Range<u64>) -> Range<u64> {
    at(range.start)..at(range.end)
}

fn mapping(range: Range<u64>, access: u8) -> Mapping {
    Mapping::new(pages(range), Content::Zeros, access)
}

fn file(range: Range<u64>, offset: u64, filled: Option<u64>) -> Mapping {
    let path = Arc::new(OpenPath::without_inode(b"/a").unwrap());
    Mapping::new(pages(range), Content::File { path, offset, filled, pages: None, _runs: None }, READ)
}

fn shown(ranges: &Ranges) -> Vec<(u64, u64, u8)> {
    let page = |address| (address - AREA.start) / PAGE;
    ranges.all().iter().map(|mapping| (page(mapping.start), page(mapping.end), mapping.access)).collect()
}

#[test]
fn random_changes_keep_the_table_in_order() {
    let mut rng = Rng::new(50);
    let (mut ranges, mut expected) = (Ranges::new(), BTreeMap::new());
    for _ in 0..20_000 {
        let start = rng.below(LAST as u32) as u64;
        let range = start..(start + 1 + rng.below(12) as u64).min(LAST);
        let access = rng.below(8) as u8;
        match rng.below(4) {
            0 => {
                let is_free = range.clone().all(|page| !expected.contains_key(&page));
                assert_eq!(ranges.insert(mapping(range.clone(), access)).is_ok(), is_free);
                if is_free {
                    expected.extend(range.map(|page| (page, access)));
                }
            }
            1 => {
                ranges.split_around(&pages(range.clone())).unwrap();
                ranges.remove(&pages(range.clone()));
                expected.retain(|page, _| !range.contains(page));
            }
            2 => {
                ranges.split_around(&pages(range.clone())).unwrap();
                ranges.within_mut(&pages(range.clone())).iter_mut().for_each(|mapping| mapping.access = access);
                ranges.join_around(&pages(range.clone()));
                expected.range_mut(range).for_each(|(_, kept)| *kept = access);
            }
            _ => {
                let is_covered = range.clone().all(|page| expected.contains_key(&page));
                assert_eq!(ranges.is_covered(&pages(range)), is_covered);
            }
        }
        for page in 0..LAST {
            assert_eq!(ranges.find(at(page)).map(|mapping| mapping.access), expected.get(&page).copied());
        }
        assert!(ranges.all().windows(2).all(|pair| pair[0].end <= pair[1].start), "{:?}", shown(&ranges));
        assert_eq!(ranges.total(), expected.len() as u64 * PAGE);
    }
}

#[test]
fn pieces_of_a_file_keep_their_place_in_it() {
    let mut ranges = Ranges::new();
    ranges.insert(file(0..10, 2 * PAGE, Some(4 * PAGE + 5))).unwrap();
    ranges.split_around(&pages(3..6)).unwrap();
    let pieces: Vec<_> = ranges
        .all()
        .iter()
        .map(|mapping| match mapping.content {
            Content::File { offset, filled, .. } => (offset / PAGE, filled.unwrap()),
            _ => panic!("it was a file"),
        })
        .collect();
    assert_eq!(pieces, [(2, 4 * PAGE + 5), (5, PAGE + 5), (8, 0)]);
}

#[test]
fn neighbours_join_only_if_one_continues_the_other() {
    let mut ranges = Ranges::new();
    ranges.insert(file(0..8, 0, None)).unwrap();
    ranges.split_around(&pages(2..4)).unwrap();
    ranges.join_around(&pages(2..4));
    assert_eq!(shown(&ranges), [(0, 8, READ)]);
    ranges.split_around(&pages(2..4)).unwrap();
    ranges.within_mut(&pages(2..4))[0].access = READ | WRITE;
    ranges.join_around(&pages(2..4));
    assert_eq!(shown(&ranges), [(0, 2, READ), (2, 4, READ | WRITE), (4, 8, READ)]);
    ranges.insert(file(8..9, 8 * PAGE, None)).unwrap();
    ranges.join_around(&pages(8..9));
    assert_eq!(ranges.all().len(), 4, "another file with the same offsets is not the same file");
}

#[test]
fn a_gap_leaves_a_page_free_and_respects_the_alignment() {
    let mut ranges = Ranges::new();
    ranges.insert(mapping(0..4, READ)).unwrap();
    ranges.insert(mapping(9..10, READ)).unwrap();
    let gap = |len: u64, align: u64| {
        ranges.find_gap(pages(0..LAST), len * PAGE, align * PAGE).map(|start| (start - AREA.start) / PAGE)
    };
    assert_eq!([gap(1, 1), gap(4, 1), gap(5, 1), gap(1, 8)], [Some(5), Some(5), Some(11), Some(8)]);
    assert_eq!([gap(LAST - 11, 1), gap(LAST - 10, 1), gap(u64::MAX / PAGE, 1)], [Some(11), None, None]);
}

#[test]
fn a_mapping_grows_only_into_free_space() {
    let mut ranges = Ranges::new();
    ranges.insert(mapping(0..2, READ)).unwrap();
    ranges.insert(mapping(4..5, WRITE)).unwrap();
    assert_eq!([ranges.grow(at(0), at(5)), ranges.grow(at(1), at(3))], [Err(Refused); 2]);
    assert_eq!([ranges.grow(at(0), at(4)), ranges.grow(at(4), at(9))], [Ok(()); 2]);
    assert_eq!(shown(&ranges), [(0, 4, READ), (4, 9, WRITE)]);
}

#[test]
fn page_flags_follow_the_access() {
    assert_eq!(page_flags(0), NO_EXECUTE);
    assert_eq!(page_flags(READ), USER | NO_EXECUTE);
    assert_eq!(page_flags(READ | WRITE), USER | WRITABLE | NO_EXECUTE);
    assert_eq!(page_flags(READ | EXECUTE), USER);
}
