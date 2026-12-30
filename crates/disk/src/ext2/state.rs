use super::{Result, SUPERBLOCK, Volume};
use crate::{Disk, put_u16, u16_at};

const STATE: usize = 58;
const PROPER: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastUse {
    Proper,
    CutShort,
}

impl<D: Disk> Volume<D> {
    fn change_state(&self, change: impl FnOnce(u16) -> u16) -> Result<u16> {
        let at = self.start + SUPERBLOCK;
        let mut superblock = self.read_sector(at)?;
        let before = u16_at(&superblock, STATE);
        let after = change(before);
        if after != before {
            put_u16(&mut superblock, STATE, after);
            self.write_sectors(at, &superblock)?;
        }
        Ok(before)
    }

    /// With a mark for errors `e2fsck` would not use the list of files that were open.
    pub fn start_use(&self) -> Result<LastUse> {
        let before = self.change_state(|state| state & !PROPER)?;
        Ok(if before == PROPER { LastUse::Proper } else { LastUse::CutShort })
    }

    pub fn end_use(&self) -> Result<()> {
        self.change_state(|state| state | PROPER).map(drop)
    }
}
