use alloc::vec::Vec;

use crate::{SECTOR, Sector};

const NONE: u32 = u32::MAX;
const PASSES: usize = 3;
const SLOTS_PER_WAITING: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub owner: u32,
    pub sector: u64,
}

#[derive(Clone, Copy)]
struct Slot {
    key: Option<Key>,
    next: u32,
    was_read: bool,
    was_read_twice: bool,
    place_in_waiting: u32,
}

impl Slot {
    fn waits(&self) -> bool {
        self.place_in_waiting != NONE
    }
}

#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub hits: u64,
    pub misses: u64,
    pub evicted: u64,
}

/// What was read twice gets a second chance, so one long read does not push it out.
pub struct Cache {
    slots: Vec<Slot>,
    data: Vec<Sector>,
    first_of_hash: Vec<u32>,
    waiting: Vec<u32>,
    hand: usize,
    counts: Counts,
}

fn filled<T: Clone>(value: T, len: usize) -> Option<Vec<T>> {
    let mut items = Vec::new();
    items.try_reserve_exact(len).ok()?;
    items.resize(len, value);
    Some(items)
}

impl Cache {
    pub const BYTES_PER_SECTOR: usize = SECTOR + size_of::<Slot>() + size_of::<u32>();

    pub const fn empty() -> Self {
        Self {
            slots: Vec::new(),
            data: Vec::new(),
            first_of_hash: Vec::new(),
            waiting: Vec::new(),
            hand: 0,
            counts: Counts { hits: 0, misses: 0, evicted: 0 },
        }
    }

    pub fn new(sectors: usize) -> Option<Self> {
        assert!(sectors.is_power_of_two() && sectors < NONE as usize);
        let unused = Slot { key: None, next: NONE, was_read: false, was_read_twice: false, place_in_waiting: NONE };
        let mut waiting = Vec::new();
        waiting.try_reserve_exact(sectors / SLOTS_PER_WAITING).ok()?;
        Some(Self {
            slots: filled(unused, sectors)?,
            data: filled([0; SECTOR], sectors)?,
            first_of_hash: filled(NONE, sectors)?,
            waiting,
            ..Self::empty()
        })
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn used(&self) -> usize {
        self.slots.iter().filter(|slot| slot.key.is_some()).count()
    }

    pub fn read_twice(&self) -> usize {
        self.slots.iter().filter(|slot| slot.key.is_some() && slot.was_read_twice).count()
    }

    fn hash(&self, key: Key) -> usize {
        let owner = u64::from(key.owner).wrapping_mul(0x100_0000_01B3);
        let mixed = key.sector.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(owner);
        (mixed >> 29 ^ mixed >> 13) as usize & (self.slots.len() - 1)
    }

    fn chain(&self, key: Key) -> impl Iterator<Item = usize> {
        let first = if self.slots.is_empty() { NONE } else { self.first_of_hash[self.hash(key)] };
        let index = |at: u32| (at != NONE).then_some(at as usize);
        core::iter::successors(index(first), move |&at| index(self.slots[at].next))
    }

    fn find(&self, key: Key) -> Option<usize> {
        self.chain(key).find(|&at| self.slots[at].key == Some(key))
    }

    fn stop_waiting(&mut self, at: usize) {
        let place = core::mem::replace(&mut self.slots[at].place_in_waiting, NONE);
        if place != NONE {
            self.waiting.swap_remove(place as usize);
            if let Some(&moved) = self.waiting.get(place as usize) {
                self.slots[moved as usize].place_in_waiting = place;
            }
        }
    }

    fn remove(&mut self, at: usize) {
        self.stop_waiting(at);
        let Some(key) = self.slots[at].key.take() else { return };
        let next = self.slots[at].next;
        let before = self.chain(key).take_while(|&other| other != at).last();
        match before {
            Some(before) => self.slots[before].next = next,
            None => {
                let hash = self.hash(key);
                self.first_of_hash[hash] = next;
            }
        }
    }

    fn free_slot(&mut self) -> usize {
        for _ in 0..self.slots.len() * PASSES {
            let at = self.hand;
            self.hand = (at + 1) % self.slots.len();
            let slot = &mut self.slots[at];
            if slot.waits() {
                continue;
            }
            if slot.key.is_none() || !(core::mem::take(&mut slot.was_read) || core::mem::take(&mut slot.was_read_twice))
            {
                return at;
            }
        }
        self.hand
    }

    pub fn get(&mut self, key: Key) -> Option<&Sector> {
        let Some(at) = self.find(key) else {
            self.counts.misses += 1;
            return None;
        };
        self.counts.hits += 1;
        let slot = &mut self.slots[at];
        slot.was_read_twice |= slot.was_read;
        slot.was_read = true;
        Some(&self.data[at])
    }

    fn place_for(&mut self, key: Key) -> usize {
        self.find(key).unwrap_or_else(|| {
            let at = self.free_slot();
            if self.slots[at].key.is_some() {
                self.remove(at);
                self.counts.evicted += 1;
            }
            let hash = self.hash(key);
            let next = core::mem::replace(&mut self.first_of_hash[hash], at as u32);
            self.slots[at] =
                Slot { key: Some(key), next, was_read: false, was_read_twice: false, place_in_waiting: NONE };
            at
        })
    }

    pub fn put(&mut self, key: Key, data: &Sector) {
        if self.slots.is_empty() {
            return;
        }
        let at = self.place_for(key);
        let is_older = self.slots[at].waits();
        if !is_older {
            self.data[at] = *data;
        }
    }

    pub fn put_waiting(&mut self, key: Key, data: &Sector) -> bool {
        let is_waiting = self.waiting(key).is_some();
        if !is_waiting && self.waiting.len() >= self.slots.len() / SLOTS_PER_WAITING {
            return false;
        }
        let at = self.place_for(key);
        if !is_waiting {
            self.slots[at].place_in_waiting = self.waiting.len() as u32;
            self.waiting.push(at as u32);
        }
        self.data[at] = *data;
        true
    }

    fn waiting_slot(&self, key: Key) -> Option<usize> {
        self.find(key).filter(|&at| self.slots[at].waits())
    }

    pub fn waiting(&self, key: Key) -> Option<&Sector> {
        self.waiting_slot(key).map(|at| &self.data[at])
    }

    pub fn take_waiting(&mut self, owner: u32, out: &mut [Sector]) -> Option<(u64, usize)> {
        let of_owner = |&at: &u32| self.slots[at as usize].key.filter(|key| key.owner == owner);
        let Key { sector: some, .. } = self.waiting.iter().rev().find_map(of_owner)?;
        let slot = |cache: &Self, sector| cache.waiting_slot(Key { owner, sector });
        let before = (0..some).rev().take(out.len() - 1).take_while(|&sector| slot(self, sector).is_some()).count();
        let first = some - before as u64;
        let mut count = 0;
        for (sector, out) in (first..).zip(out) {
            let Some(at) = slot(self, sector) else { break };
            *out = self.data[at];
            self.stop_waiting(at);
            count += 1;
        }
        Some((first, count))
    }

    pub fn forget(&mut self, first: Key, count: u32) {
        if count as usize <= self.slots.len() {
            for sector in (0..u64::from(count)).filter_map(|index| first.sector.checked_add(index)) {
                if let Some(at) = self.find(Key { sector, ..first }) {
                    self.remove(at);
                }
            }
        } else {
            let last = first.sector.saturating_add(count.into());
            self.forget_where(|key| key.owner == first.owner && (first.sector..last).contains(&key.sector));
        }
    }

    /// What waits for the disk is nowhere else yet, so it stays.
    pub fn forget_where(&mut self, is_old: impl Fn(Key) -> bool) {
        for at in 0..self.slots.len() {
            if !self.slots[at].waits() && self.slots[at].key.is_some_and(&is_old) {
                self.remove(at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn sectors_that_wait_for_the_disk_are_not_forgotten() {
        let mut cache = Cache::new(64).unwrap();
        let key = |sector| Key { owner: 1, sector };
        cache.put(key(1), &[1; SECTOR]);
        assert!(cache.put_waiting(key(2), &[2; SECTOR]));
        cache.forget_where(|_| true);
        assert_eq!(cache.get(key(1)), None);
        assert_eq!(cache.get(key(2)), Some(&[2; SECTOR]));
        let mut out = [[0; SECTOR]];
        assert_eq!((cache.take_waiting(1, &mut out), out), (Some((2, 1)), [[2; SECTOR]]));
        cache.forget_where(|_| true);
        assert_eq!(cache.get(key(2)), None);
    }

    #[test]
    fn it_keeps_and_drops_the_same_sectors_as_the_c() {
        let mut recording = Recording::open("block_cache");
        let mut rng = Rng::new(17);
        let mut cache = Cache::new(256).unwrap();
        for round in 0..30 {
            let mut fold = Fold::default();
            for step in 0..3000u32 {
                let key = Key {
                    owner: rng.below(4) as u32 * 5,
                    sector: rng.below(if round % 2 == 0 { 100 } else { 900 }) as u64,
                };
                match rng.below(64) {
                    0 => cache.forget(key, rng.below(500) as u32),
                    1 if rng.below(8) == 0 => cache.forget_where(|other| other.owner == key.owner),
                    2 if rng.below(64) == 0 => cache.forget_where(|_| true),
                    3..=30 => cache.put(key, &[(step ^ key.sector as u32) as u8; SECTOR]),
                    _ => fold.number(cache.get(key).map_or(-1, |data| i64::from(data[SECTOR - 1]))),
                }
            }
            fold.number(cache.used() as i64);
            fold.number(cache.read_twice() as i64);
            for count in [cache.counts().hits, cache.counts().misses, cache.counts().evicted] {
                fold.number(count as i64);
            }
            recording.check_fold(&alloc::format!("round {round}"), &mut fold);
        }
        recording.finish();
    }

    #[test]
    fn writes_wait_in_the_cache_and_leave_in_runs() {
        let mut cache = Cache::new(256).unwrap();
        let key = |sector| Key { owner: 1, sector };
        for sector in [12, 10, 11, 40, 13] {
            assert!(cache.put_waiting(key(sector), &[1; SECTOR]));
        }
        assert!(cache.put_waiting(key(11), &[2; SECTOR]));
        assert!(cache.put_waiting(Key { owner: 2, sector: 14 }, &[3; SECTOR]));
        cache.put(key(11), &[9; SECTOR]);
        assert_eq!(cache.get(key(11)), Some(&[2; SECTOR]), "the disk has something older");
        for sector in 1000..2000 {
            cache.put(key(sector), &[0; SECTOR]);
        }
        let mut out = [[0; SECTOR]; 8];
        let mut runs = Vec::new();
        while let Some((first, count)) = cache.take_waiting(1, &mut out) {
            runs.push((first, out[..count].iter().map(|sector| sector[0]).collect::<Vec<_>>()));
        }
        runs.sort_unstable();
        assert_eq!(runs, [(10, vec![1, 2, 1, 1]), (40, vec![1])]);
        assert_eq!(cache.waiting(key(11)), None);
        assert_eq!(cache.waiting(Key { owner: 2, sector: 14 }), Some(&[3; SECTOR]));
    }

    #[test]
    fn only_a_part_of_the_cache_can_wait() {
        let mut cache = Cache::new(256).unwrap();
        let key = |sector| Key { owner: 0, sector };
        let kept = (0..200).take_while(|&sector| cache.put_waiting(key(sector * 2), &[7; SECTOR])).count();
        assert_eq!(kept, 64);
        assert!(cache.put_waiting(key(0), &[8; SECTOR]), "it waits already");
        cache.forget(key(0), 3);
        assert!(cache.put_waiting(key(1), &[9; SECTOR]));
        assert!(cache.put_waiting(key(3), &[9; SECTOR]));
        assert!(!cache.put_waiting(key(5), &[9; SECTOR]));
        assert!(!Cache::empty().put_waiting(key(0), &[0; SECTOR]));
    }
}
