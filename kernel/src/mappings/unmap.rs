use core::sync::atomic::Ordering::*;

use super::write_back::Tables;
use super::*;
use crate::memory::swap;
use crate::memory::tables::{self, HUGE, PRESENT};

impl Space {
    pub fn cuts_huge(&self, range: &Range<u64>) -> bool {
        self.ranges.within(range).iter().any(|mapping| {
            let (start, end) = (range.start.max(mapping.start), range.end.min(mapping.end));
            mapping.is_huge() && (start | end) % HUGE_PAGE != 0
        })
    }

    pub fn unmap(&mut self, process: Process, range: &Range<u64>) -> Result<(), Refused> {
        if self.cuts_huge(range) || self.ranges.within(range).iter().any(|mapping| mapping.is_sealed) {
            return Err(Refused);
        }
        self.ranges.split_around(range)?;
        self.write_back(&Tables::of(process), range);
        for mapping in self.ranges.within(range) {
            drop_pages(process, mapping.start..mapping.end);
        }
        self.ranges.remove(range);
        Ok(())
    }
}

pub fn drop_pages(process: Process, range: Range<u64>) -> u64 {
    let mut leaving = Leaving::new(process);
    let mut count = 0;
    for (address, entry) in tables::pages(root_of(process), range) {
        let value = entry.swap(0, AcqRel);
        tables::forget(address);
        if value & PRESENT == 0 {
            swap::release((value / PAGE) as usize);
        } else if value & HUGE != 0 {
            leaving.add_huge(value & ADDRESS & !(HUGE_PAGE - 1));
        } else {
            leaving.add(value & ADDRESS);
        }
        count += 1;
    }
    count
}
