use alloc::vec::Vec;

use crate::{SECTOR, Sector};

const NONE: u32 = u32::MAX;
const PASSES: usize = 3;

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
            hand: 0,
            counts: Counts { hits: 0, misses: 0, evicted: 0 },
        }
    }

    pub fn new(sectors: usize) -> Option<Self> {
        assert!(sectors.is_power_of_two() && sectors < NONE as usize);
        let unused = Slot { key: None, next: NONE, was_read: false, was_read_twice: false };
        Some(Self {
            slots: filled(unused, sectors)?,
            data: filled([0; SECTOR], sectors)?,
            first_of_hash: filled(NONE, sectors)?,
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

    fn remove(&mut self, at: usize) {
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

    pub fn put(&mut self, key: Key, data: &Sector) {
        if self.slots.is_empty() {
            return;
        }
        let at = self.find(key).unwrap_or_else(|| {
            let at = self.free_slot();
            if self.slots[at].key.is_some() {
                self.remove(at);
                self.counts.evicted += 1;
            }
            let hash = self.hash(key);
            let next = core::mem::replace(&mut self.first_of_hash[hash], at as u32);
            self.slots[at] = Slot { key: Some(key), next, was_read: false, was_read_twice: false };
            at
        });
        self.data[at] = *data;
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

    pub fn forget_where(&mut self, is_old: impl Fn(Key) -> bool) {
        for at in 0..self.slots.len() {
            if self.slots[at].key.is_some_and(&is_old) {
                self.remove(at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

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
}
