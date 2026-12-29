use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};

use super::write_back::Tables;
use super::{MOST_PROCESSES, Space};
use crate::lock::{TaskLock, with_interrupts};
use crate::memory::space as address_space;
use crate::task;

/// Every process has one, and a program that is just being loaded has another.
const MOST: usize = 2 * MOST_PROCESSES;

const NOBODY: u32 = 0;
const IS_GOING: u32 = u32::MAX;

struct Place {
    space: TaskLock<Space>,
    root: AtomicU64,
    heap_start: AtomicU64,
    heap_end: AtomicU64,
    users: AtomicU32,
    visitors: AtomicU32,
}

static PLACES: [Place; MOST] = [const { Place::EMPTY }; MOST];

/// A child of `vfork` uses the one of its parent until it starts a program.
#[derive(Clone, Copy)]
pub struct Memory(&'static Place);

pub struct Visit(Option<Memory>);

impl Place {
    #[expect(clippy::declare_interior_mutable_const, reason = "only the start value of the table")]
    const EMPTY: Self = Self {
        space: TaskLock::new(Space::EMPTY),
        root: AtomicU64::new(0),
        heap_start: AtomicU64::new(0),
        heap_end: AtomicU64::new(0),
        users: AtomicU32::new(NOBODY),
        visitors: AtomicU32::new(0),
    };
}

impl PartialEq for Memory {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::eq(self.0, other.0)
    }
}

impl Eq for Memory {}

impl Memory {
    pub fn new() -> Option<Self> {
        let is_taken = |place: &&Place| place.users.compare_exchange(NOBODY, 1, AcqRel, Relaxed).is_ok();
        let memory = Self(PLACES.iter().find(is_taken)?);
        memory.set_heap(0, 0);
        Some(memory)
    }

    pub fn number(self) -> usize {
        (core::ptr::from_ref(self.0).addr() - PLACES.as_ptr().addr()) / size_of::<Place>()
    }

    pub fn with_number(number: usize) -> Option<Self> {
        PLACES.get(number).map(Self)
    }

    pub(super) fn space(self) -> &'static TaskLock<Space> {
        &self.0.space
    }

    pub fn root(self) -> u64 {
        self.0.root.load(SeqCst)
    }

    pub(super) fn set_root(self, root: u64) {
        self.0.root.store(root, SeqCst);
    }

    pub fn heap(self) -> [u64; 2] {
        [&self.0.heap_start, &self.0.heap_end].map(|end| end.load(Relaxed))
    }

    pub fn set_heap(self, start: u64, end: u64) {
        self.0.heap_start.store(start, Relaxed);
        self.0.heap_end.store(end, Relaxed);
    }

    pub fn share(self) -> Self {
        self.0.users.fetch_add(1, AcqRel);
        self
    }

    pub fn is_shared(self) -> bool {
        self.0.users.load(Acquire) > 1
    }

    /// The process has another memory by now or none, and no CPU uses these tables for it any more. The last user takes
    /// it down.
    pub fn leave(self) {
        let one_less = |users| if users == 1 { IS_GOING } else { users - 1 };
        if self.0.users.update(AcqRel, Acquire, one_less) != 1 {
            return;
        }
        let before = {
            let mut space = self.0.space.lock();
            space.write_back(&Tables::of_nobody(self.root()), &(0..u64::MAX));
            core::mem::replace(&mut *space, Space::EMPTY)
        };
        drop(before);
        let root = self.0.root.swap(0, SeqCst);
        // A visitor can wait for the list of mappings, which is not locked here.
        while self.0.visitors.load(SeqCst) != 0 {
            with_interrupts(task::give_way);
        }
        address_space::destroy(root);
        self.0.users.store(NOBODY, Release);
    }
}

impl Visit {
    /// The process can change to another memory between the look and the visit.
    pub fn new(memory: impl Fn() -> Option<Memory>) -> Self {
        loop {
            let Some(found) = memory() else { return Self(None) };
            found.0.visitors.fetch_add(1, SeqCst);
            let visit = Self(Some(found));
            if memory() == Some(found) {
                return visit;
            }
        }
    }

    pub fn root(&self) -> Option<u64> {
        self.0.map(Memory::root).filter(|&root| root != 0)
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        if let Some(memory) = self.0 {
            memory.0.visitors.fetch_sub(1, SeqCst);
        }
    }
}
