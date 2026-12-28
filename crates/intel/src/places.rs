use alloc::vec::Vec;
use core::ops::Range;

pub struct Places {
    space: Range<u64>,
    /// In order.
    taken: Vec<Range<u64>>,
}

impl Places {
    pub const fn new(space: Range<u64>) -> Self {
        Self { space, taken: Vec::new() }
    }

    pub fn take(&mut self, len: u64, align: u64) -> Option<u64> {
        let mut start = self.space.start.checked_next_multiple_of(align)?;
        let mut index = 0;
        for taken in &self.taken {
            if start.checked_add(len)? <= taken.start {
                break;
            }
            start = start.max(taken.end.checked_next_multiple_of(align)?);
            index += 1;
        }
        let end = start.checked_add(len).filter(|&end| end <= self.space.end)?;
        self.taken.try_reserve(1).ok()?;
        self.taken.insert(index, start..end);
        Some(start)
    }

    pub fn give_back(&mut self, start: u64) {
        if let Ok(index) = self.taken.binary_search_by_key(&start, |taken| taken.start) {
            self.taken.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_are_used_again() {
        let mut places = Places::new(100..1000);
        let starts = [100, 200, 300].map(|len| places.take(len, 100));
        assert_eq!(starts, [Some(100), Some(200), Some(400)]);
        assert_eq!((places.take(301, 1), places.take(300, 1), places.take(1, 1)), (None, Some(700), None));
        places.give_back(200);
        places.give_back(200);
        assert_eq!((places.take(150, 1), places.take(50, 1), places.take(1, 1)), (Some(200), Some(350), None));
    }

    #[test]
    fn places_are_aligned_and_never_past_the_end() {
        let mut places = Places::new(10..u64::MAX);
        assert_eq!((places.take(5, 64), places.take(5, 64)), (Some(64), Some(128)));
        assert_eq!(places.take(u64::MAX, 1), None);
    }
}
