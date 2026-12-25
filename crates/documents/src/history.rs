use alloc::vec::Vec;

const MOST_CHANGES: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Insert,
    DeleteBefore,
    DeleteAfter,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Change {
    pub at: usize,
    pub byte: u8,
    pub kind: Kind,
    group: u32,
}

#[derive(Default)]
pub(crate) struct History {
    changes: Vec<Change>,
    done: usize,
    group: u32,
    continues_with: Option<(Kind, usize)>,
}

impl History {
    pub fn count(&self) -> usize {
        self.done
    }

    pub fn record(&mut self, at: usize, byte: u8, kind: Kind) {
        self.changes.truncate(self.done);
        if self.changes.len() == MOST_CHANGES {
            self.changes.drain(..MOST_CHANGES / 2);
        }
        if self.changes.is_empty() || self.continues_with != Some((kind, at)) {
            self.group += 1;
        }
        self.changes.push(Change { at, byte, kind, group: self.group });
        self.done = self.changes.len();
        self.continues_with = match kind {
            Kind::Insert => Some((kind, at + 1)),
            Kind::DeleteBefore => at.checked_sub(1).map(|at| (kind, at)),
            Kind::DeleteAfter => Some((kind, at)),
        };
    }

    pub fn end_group(&mut self) {
        self.continues_with = None;
    }

    pub fn join_since(&mut self, count: usize) {
        let group = self.group;
        if let Some(changes) = self.changes.get_mut(count..self.done).filter(|changes| changes.len() > 1) {
            changes.iter_mut().for_each(|change| change.group = group);
            self.end_group();
        }
    }

    pub fn take_back(&mut self) -> Vec<Change> {
        let done = &self.changes[..self.done];
        let group = done.last().map(|change| change.group);
        let count = done.iter().rev().take_while(|change| Some(change.group) == group).count();
        self.done -= count;
        if count > 0 {
            self.end_group();
        }
        self.changes[self.done..self.done + count].iter().rev().copied().collect()
    }

    pub fn take_again(&mut self) -> Vec<Change> {
        let undone = &self.changes[self.done..];
        let group = undone.first().map(|change| change.group);
        let count = undone.iter().take_while(|change| Some(change.group) == group).count();
        self.done += count;
        if count > 0 {
            self.end_group();
        }
        self.changes[self.done - count..self.done].into()
    }
}
