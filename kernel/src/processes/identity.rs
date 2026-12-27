use super::capabilities::{Capabilities, Capability};
use super::{MOST, Process};
use crate::lock::Lock;

pub const ROOT: u32 = 0;
pub const MOST_GROUPS: usize = 32;

pub const RUN: u32 = 1;
pub const WRITE: u32 = 2;
pub const READ: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ids {
    pub real: u32,
    pub effective: u32,
    pub saved: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Groups {
    ids: [u32; MOST_GROUPS],
    count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub user: Ids,
    pub group: Ids,
    pub groups: Groups,
    pub never_gains: bool,
    pub capabilities: Capabilities,
}

#[derive(Debug, PartialEq, Eq)]
pub struct NotAllowed;

static IDENTITIES: [Lock<Identity>; MOST] = [const { Lock::new(Identity::ROOT) }; MOST];

impl Ids {
    const fn all(id: u32) -> Self {
        Self { real: id, effective: id, saved: id }
    }

    pub fn has(self, id: u32) -> bool {
        [self.real, self.effective, self.saved].contains(&id)
    }

    pub fn become_one(&mut self, id: u32, is_root: bool) -> Result<(), NotAllowed> {
        if is_root {
            *self = Self::all(id);
        } else if id == self.real || id == self.saved {
            self.effective = id;
        } else {
            return Err(NotAllowed);
        }
        Ok(())
    }

    /// The saved one follows whenever the real one is given, so that a program can give up what it had for good.
    pub fn change_two(&mut self, real: Option<u32>, effective: Option<u32>, is_root: bool) -> Result<(), NotAllowed> {
        let may_be_real = |id| is_root || id == self.real || id == self.effective;
        if !real.is_none_or(may_be_real) || !effective.is_none_or(|id| is_root || self.has(id)) {
            return Err(NotAllowed);
        }
        let new = effective.unwrap_or(self.effective);
        if real.is_some() || effective.is_some_and(|id| id != self.real) {
            self.saved = new;
        }
        (self.real, self.effective) = (real.unwrap_or(self.real), new);
        Ok(())
    }

    pub fn change_all(&mut self, [real, effective, saved]: [Option<u32>; 3], is_root: bool) -> Result<(), NotAllowed> {
        if ![real, effective, saved].into_iter().flatten().all(|id| is_root || self.has(id)) {
            return Err(NotAllowed);
        }
        *self = Self {
            real: real.unwrap_or(self.real),
            effective: effective.unwrap_or(self.effective),
            saved: saved.unwrap_or(self.saved),
        };
        Ok(())
    }

    fn start_program(&mut self, owner: Option<u32>) {
        self.effective = owner.unwrap_or(self.effective);
        self.saved = self.effective;
    }
}

impl Groups {
    const NONE: Self = Self { ids: [0; MOST_GROUPS], count: 0 };

    pub fn new(ids: &[u32]) -> Option<Self> {
        let mut new = Self { count: ids.len(), ..Self::NONE };
        new.ids.get_mut(..ids.len())?.copy_from_slice(ids);
        Some(new)
    }

    pub fn all(&self) -> &[u32] {
        &self.ids[..self.count]
    }
}

impl Identity {
    pub const ROOT: Self = Self {
        user: Ids::all(ROOT),
        group: Ids::all(ROOT),
        groups: Groups::NONE,
        never_gains: false,
        capabilities: Capabilities::OF_ROOT,
    };

    pub fn can(&self, capability: Capability) -> bool {
        self.capabilities.has(capability)
    }

    pub fn change_user<T, E>(&mut self, run: impl FnOnce(&mut Ids, bool) -> Result<T, E>) -> Result<T, E> {
        let before = self.user;
        let result = run(&mut self.user, self.capabilities.has(Capability::SetUsers));
        self.capabilities.follow_user(before, self.user);
        result
    }

    pub fn is_in(&self, group: u32) -> bool {
        self.group.effective == group || self.groups.all().contains(&group)
    }

    pub fn as_real(self) -> Self {
        let mut real = Self { user: Ids::all(self.user.real), group: Ids::all(self.group.real), ..self };
        real.capabilities.follow_user(self.user, real.user);
        real
    }

    pub fn may(&self, [user, group]: [u32; 2], mode: u32, wanted: u32) -> bool {
        const SOMEBODY: u32 = 0o111;
        if self.can(Capability::IgnorePermissions) {
            return wanted & RUN == 0 || mode & SOMEBODY != 0;
        }
        let granted = match () {
            () if self.user.effective == user => mode >> 6,
            () if self.is_in(group) => mode >> 3,
            () => mode,
        };
        granted & wanted == wanted
    }

    pub fn may_signal(&self, other: &Self) -> bool {
        self.can(Capability::SignalAnyone)
            || [self.user.real, self.user.effective].iter().any(|id| [other.user.real, other.user.saved].contains(id))
    }

    /// Only if all of them are the same is the other one no more than this one.
    pub fn may_look_into(&self, other: &Self) -> bool {
        self.can(Capability::LookIntoAnyone)
            || other.user == Ids::all(self.user.effective) && other.group == Ids::all(self.group.effective)
    }

    pub fn for_program(mut self, [user, group]: [u32; 2], mode: u32) -> Self {
        const AS_USER: u32 = 0o4000;
        const AS_GROUP: u32 = 0o2010;
        let gains = |bits| mode & bits == bits && !self.never_gains;
        let (as_user, as_group) = (gains(AS_USER), gains(AS_GROUP));
        self.user.start_program(as_user.then_some(user));
        self.group.start_program(as_group.then_some(group));
        self.capabilities.start_program(self.user);
        self
    }

    pub fn has_gained(&self) -> bool {
        self.user.real != self.user.effective || self.group.real != self.group.effective
    }
}

pub fn of(process: Process) -> Identity {
    *IDENTITIES[process.slot()].lock()
}

pub fn set(process: Process, new: Identity) {
    *IDENTITIES[process.slot()].lock() = new;
}

pub fn change<T>(process: Process, run: impl FnOnce(&mut Identity) -> T) -> T {
    run(&mut IDENTITIES[process.slot()].lock())
}

pub fn can(process: Process, capability: Capability) -> bool {
    IDENTITIES[process.slot()].lock().can(capability)
}

pub fn start(process: Process) {
    set(process, Identity::ROOT);
}

pub fn fork(child: Process, parent: Process) {
    set(child, of(parent));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: u32) -> Identity {
        let mut someone = Identity { group: Ids::all(id), ..Identity::ROOT };
        assert_eq!(someone.change_user(|own, is_allowed| own.become_one(id, is_allowed)), Ok(()));
        someone
    }

    #[test]
    fn root_becomes_anyone_and_nobody_goes_back() {
        let mut ids = Ids::all(ROOT);
        assert_eq!(ids.become_one(33, true), Ok(()));
        assert_eq!(ids, Ids::all(33));
        assert_eq!(ids.become_one(0, false), Err(NotAllowed));
        assert_eq!(ids.change_all([None, Some(0), None], false), Err(NotAllowed));
        assert_eq!(ids.change_two(Some(33), Some(33), false), Ok(()));
    }

    #[test]
    fn a_program_puts_its_rights_away_for_a_while() {
        let mut ids = Ids::all(ROOT);
        assert_eq!(ids.change_two(None, Some(7), true), Ok(()));
        assert_eq!(ids, Ids { real: 0, effective: 7, saved: 7 });
        let mut ids = Ids::all(ROOT);
        assert_eq!(ids.change_all([None, Some(7), None], true), Ok(()));
        assert_eq!(ids.become_one(0, false), Ok(()));
        assert_eq!(ids.effective, 0);
    }

    #[test]
    fn the_first_class_that_fits_decides() {
        let mut someone = user(5);
        someone.groups = Groups::new(&[20, 30]).expect("two groups");
        for (owners, mode, wanted, is_allowed) in [
            ([5, 9], 0o600, READ | WRITE, true),
            ([5, 9], 0o077, READ, false),
            ([6, 5], 0o640, READ, true),
            ([6, 30], 0o640, READ, true),
            ([6, 30], 0o604, READ, false),
            ([6, 9], 0o604, READ, true),
            ([6, 9], 0o604, WRITE, false),
        ] {
            assert_eq!(someone.may(owners, mode, wanted), is_allowed, "{owners:?} {mode:o} {wanted}");
        }
        assert!(Identity::ROOT.may([5, 5], 0, READ | WRITE) && !Identity::ROOT.may([5, 5], 0o644, RUN));
        assert_eq!(Groups::new(&[0; MOST_GROUPS + 1]), None);
    }

    #[test]
    fn a_marked_program_runs_as_its_owner() {
        let started = user(5).for_program([0, 0], 0o4755);
        assert_eq!(started.user, Ids { real: 5, effective: 0, saved: 0 });
        assert!(started.has_gained() && started.group == Ids::all(5));
        let bound = Identity { never_gains: true, ..user(5) };
        assert_eq!(bound.for_program([0, 0], 0o6755), bound);
        assert!(!user(5).may_look_into(&started) && !user(6).may_signal(&user(5)) && user(5).may_signal(&started));
    }
}
