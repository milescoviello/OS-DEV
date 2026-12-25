use alloc::vec::Vec;
use core::cell::RefCell;

use crate::{Disk, SECTOR, Sector, u32_at, u64_at};

pub const MOST_SECTORS: usize = 62;
/// One sector says what follows, then come the sectors themselves, and the last one makes it count.
pub const LEN: u64 = MOST_SECTORS as u64 + 2;

const START: u32 = u32::from_le_bytes(*b"JBL1");
const END: u32 = u32::from_le_bytes(*b"JCM1");
const TARGETS: usize = 16;

struct State {
    sequence: u32,
    pending: Option<Vec<(u64, Sector)>>,
    crashes: bool,
}

/// A disk on which several sectors change together or not at all, also when the power fails in between.
pub struct Journal<D> {
    disk: D,
    start: u64,
    state: RefCell<State>,
}

fn checksum<'a>(sectors: impl Iterator<Item = &'a Sector>) -> u32 {
    sectors.flatten().fold(0x811C_9DC5, |sum: u32, &byte| (sum ^ u32::from(byte)).wrapping_mul(16_777_619))
}

fn header(words: [u32; 4]) -> Sector {
    let mut sector = [0; SECTOR];
    sector.as_chunks_mut::<4>().0.iter_mut().zip(words).for_each(|(to, word)| *to = word.to_le_bytes());
    sector
}

impl<D: Disk> Journal<D> {
    /// Finishes what a crash interrupted. Answers also whether there was something to finish.
    pub fn open(disk: D, start: u64) -> Option<(Self, bool)> {
        let journal = Self { disk, start, state: RefCell::new(State { sequence: 1, pending: None, crashes: false }) };
        let was_replayed = journal.recover()?;
        Some((journal, was_replayed))
    }

    pub fn format(disk: &D, start: u64) -> Option<()> {
        disk.write(start, &[0; SECTOR])?;
        disk.write(start + LEN - 1, &[0; SECTOR])
    }

    pub fn disk(&self) -> &D {
        &self.disk
    }

    fn end(&self) -> u64 {
        self.start + LEN - 1
    }

    /// The first sector counts only with the last one of the same sequence, so an old last one means nothing.
    pub fn recover(&self) -> Option<bool> {
        let (first, last) = (self.disk.sector(self.start)?, self.disk.sector(self.end())?);
        let word = |sector: &Sector, index: usize| u32_at(sector, index * 4);
        let mut state = self.state.borrow_mut();
        state.pending = None;
        if word(&first, 0) != START {
            state.sequence = if word(&last, 0) == END { word(&last, 1).wrapping_add(1) } else { 1 };
            return Some(false);
        }
        let (sequence, count) = (word(&first, 1), word(&first, 2) as usize);
        state.sequence = sequence.wrapping_add(1);
        let mut is_whole = false;
        if (1..=MOST_SECTORS).contains(&count) {
            let mut sectors = Vec::new();
            sectors.try_reserve_exact(count).ok()?;
            for index in 0..count {
                sectors.push(self.disk.sector(self.start + 1 + index as u64)?);
            }
            is_whole =
                [END, sequence, count as u32, checksum(sectors.iter())] == core::array::from_fn(|i| word(&last, i));
            for (index, sector) in sectors.iter().enumerate().filter(|_| is_whole) {
                self.disk.write(u64_at(&first, TARGETS + index * 8), sector)?;
            }
        }
        self.disk.write(self.start, &[0; SECTOR])?;
        Some(is_whole)
    }

    pub fn begin(&self) {
        self.state.borrow_mut().pending = Some(Vec::new());
    }

    pub fn abort(&self) {
        self.state.borrow_mut().pending = None;
    }

    /// From the end of this on, a crash no longer loses the change.
    fn log(&self, pending: &[(u64, Sector)]) -> Option<()> {
        let sequence = self.state.borrow().sequence;
        let count = pending.len() as u32;
        let mut first = header([START, sequence, count, 0]);
        for ((target, _), to) in pending.iter().zip(first[TARGETS..].as_chunks_mut::<8>().0) {
            *to = target.to_le_bytes();
        }
        self.disk.write(self.start, &first)?;
        for ((_, sector), at) in pending.iter().zip(self.start + 1..) {
            self.disk.write(at, sector)?;
        }
        let sum = checksum(pending.iter().map(|(_, sector)| sector));
        self.disk.write(self.end(), &header([END, sequence, count, sum]))?;
        self.state.borrow_mut().sequence = sequence.wrapping_add(1);
        Some(())
    }

    pub fn commit(&self) -> Option<()> {
        let pending = self.state.borrow_mut().pending.take()?;
        if pending.is_empty() {
            return Some(());
        }
        self.log(&pending)?;
        if core::mem::take(&mut self.state.borrow_mut().crashes) {
            return Some(());
        }
        pending.iter().try_for_each(|(target, sector)| self.disk.write(*target, sector))?;
        self.disk.write(self.start, &[0; SECTOR])
    }

    /// For tests: the next change stops where a crash right after its last sector in the journal would stop it.
    pub fn crash_at_next_commit(&self) {
        self.state.borrow_mut().crashes = true;
    }
}

impl<D: Disk> Disk for Journal<D> {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.disk.read(first, out)?;
        let state = self.state.borrow();
        let sectors = out.as_chunks_mut::<SECTOR>().0;
        for (target, sector) in state.pending.iter().flatten() {
            let index = target.checked_sub(first).and_then(|index| usize::try_from(index).ok());
            if let Some(out) = index.and_then(|index| sectors.get_mut(index)) {
                *out = *sector;
            }
        }
        Some(())
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        let mut state = self.state.borrow_mut();
        let Some(pending) = &mut state.pending else { return self.disk.write(first, data) };
        for (target, sector) in (first..).zip(data.as_chunks::<SECTOR>().0) {
            if (self.start..self.start + LEN).contains(&target) {
                return None;
            }
            if let Some(known) = pending.iter_mut().find(|known| known.0 == target) {
                known.1 = *sector;
            } else {
                if pending.len() == MOST_SECTORS {
                    return None;
                }
                pending.try_reserve(1).ok()?;
                pending.push((target, *sector));
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;
    use crate::test_disk::TestDisk;
    use testkit::Rng;

    const START_AT: u64 = 400;

    struct Failing<'a> {
        disk: &'a TestDisk,
        writes_left: Cell<usize>,
    }

    impl Disk for Failing<'_> {
        fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
            self.disk.read(first, out)
        }

        fn write(&self, first: u64, data: &[u8]) -> Option<()> {
            self.writes_left.set(self.writes_left.get().checked_sub(1)?);
            self.disk.write(first, data)
        }
    }

    fn change_with_power_for(disk: &TestDisk, targets: &[u64], value: u8, writes: usize) {
        let failing = Failing { disk, writes_left: Cell::new(usize::MAX) };
        let (journal, _) = Journal::open(failing, START_AT).unwrap();
        journal.disk.writes_left.set(writes);
        journal.begin();
        targets.iter().for_each(|&target| journal.write(target, &[value; SECTOR]).unwrap());
        assert!(targets.iter().all(|&target| journal.sector(target) == Some([value; SECTOR])));
        journal.commit();
    }

    #[test]
    fn a_crash_at_any_write_leaves_the_old_or_the_new_state() {
        let mut rng = Rng::new(1234);
        let (mut old, mut new) = (0, 0);
        for round in 0..300 {
            let count = if round == 0 { MOST_SECTORS } else { 1 + rng.below(8) };
            let first = rng.below(300) as u64;
            let targets: Vec<u64> = (0..count as u64).map(|index| first + index).collect();
            for writes in 0..2 * count + 4 {
                let disk = TestDisk::new(512);
                targets.iter().for_each(|&target| disk.write(target, &[1; SECTOR]).unwrap());
                change_with_power_for(&disk, &targets, 2, writes);
                let (journal, _) = Journal::open(&disk, START_AT).unwrap();
                let values: Vec<_> = targets.iter().map(|&target| journal.sector(target).unwrap()).collect();
                assert!(values.windows(2).all(|pair| pair[0] == pair[1]), "torn after {writes} writes");
                assert!([[1; SECTOR], [2; SECTOR]].contains(&values[0]));
                if values[0][0] == 1 {
                    old += 1
                } else {
                    new += 1
                }
                assert_eq!(journal.recover(), Some(false));
            }
        }
        assert!(old > 100 && new > 100);
    }

    #[test]
    fn an_old_last_sector_does_not_finish_a_new_change() {
        let disk = TestDisk::new(512);
        change_with_power_for(&disk, &[50], 1, usize::MAX);
        disk.write(60, &[7; SECTOR]).unwrap();
        change_with_power_for(&disk, &[60], 2, 1);
        let (journal, was_replayed) = Journal::open(&disk, START_AT).unwrap();
        assert!(!was_replayed);
        assert_eq!(journal.sector(60), Some([7; SECTOR]));
    }

    #[test]
    fn a_change_can_be_given_up_and_has_a_limit() {
        let disk = TestDisk::new(512);
        let (journal, _) = Journal::open(&disk, START_AT).unwrap();
        journal.begin();
        journal.write(42, &[9; SECTOR]).unwrap();
        journal.abort();
        assert_eq!(journal.sector(42), Some([0; SECTOR]));
        journal.begin();
        assert_eq!(journal.write(START_AT, &[1; SECTOR]), None);
        assert!((0..MOST_SECTORS as u64).all(|target| journal.write(target, &[1; SECTOR]).is_some()));
        assert_eq!(journal.write(100, &[1; SECTOR]), None);
        assert_eq!(journal.write(5, &[2; SECTOR]), Some(()));
        assert_eq!(disk.sector(5), Some([0; SECTOR]));
        assert_eq!(journal.commit(), Some(()));
        assert_eq!(disk.sector(5), Some([2; SECTOR]));
    }

    #[test]
    fn a_damaged_journal_changes_nothing_else() {
        let mut rng = Rng::new(9);
        for _ in 0..2000 {
            let disk = TestDisk::new(512);
            let (journal, _) = Journal::open(&disk, START_AT).unwrap();
            journal.begin();
            journal.write(10, &[3; SECTOR]).unwrap();
            journal.crash_at_next_commit();
            journal.commit().unwrap();
            let at = (START_AT as usize + [0, 1, LEN as usize - 1][rng.below(3)]) * SECTOR + rng.below(24);
            disk.data.borrow_mut()[at] ^= 1 + rng.below(255) as u8;
            let _ = Journal::open(&disk, START_AT);
            let other = |sector: usize| {
                sector != 10 && !(START_AT as usize..START_AT as usize + LEN as usize).contains(&sector)
            };
            let is_clean =
                disk.data.borrow().chunks(SECTOR).enumerate().all(|(at, sector)| !other(at) || sector == [0; SECTOR]);
            assert!(is_clean || at / SECTOR == START_AT as usize);
        }
    }
}
