extern crate std;

use core::cell::RefCell;
use std::vec::Vec;

use crate::{Disk, SECTOR};

pub struct TestDisk {
    pub data: RefCell<Vec<u8>>,
}

impl TestDisk {
    pub fn new(sectors: usize) -> Self {
        Self { data: RefCell::new(std::vec![0; sectors * SECTOR]) }
    }

    fn range(first: u64, len: usize) -> Option<core::ops::Range<usize>> {
        let start = usize::try_from(first).ok()?.checked_mul(SECTOR)?;
        Some(start..start.checked_add(len)?)
    }
}

impl Disk for TestDisk {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        out.copy_from_slice(self.data.borrow().get(Self::range(first, out.len())?)?);
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.data.borrow_mut().get_mut(Self::range(first, data.len())?)?.copy_from_slice(data);
        Some(())
    }
}
