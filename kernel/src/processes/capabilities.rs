use super::identity::{Ids, NotAllowed, ROOT};

pub const COUNT: u32 = 41;
const ALL: u64 = (1 << COUNT) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    ChangeOwners = 0,
    IgnorePermissions = 1,
    ActAsOwner = 3,
    KeepSpecialRights = 4,
    SignalAnyone = 5,
    SetGroups = 6,
    SetUsers = 7,
    DropCapabilities = 8,
    UseFirstPorts = 10,
    ManageNetwork = 12,
    UseRawPackets = 13,
    ChangeRoot = 18,
    LookIntoAnyone = 19,
    Administer = 21,
    Restart = 22,
    Prefer = 23,
    RaiseLimits = 24,
    SetClock = 25,
    MakeDevices = 27,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub effective: u64,
    pub permitted: u64,
    pub inheritable: u64,
    pub bounding: u64,
    pub are_kept: bool,
}

impl Capabilities {
    pub const OF_ROOT: Self = Self { effective: ALL, permitted: ALL, inheritable: 0, bounding: ALL, are_kept: false };

    pub fn has(&self, capability: Capability) -> bool {
        self.effective & 1 << capability as u32 != 0
    }

    pub fn follow_user(&mut self, before: Ids, now: Ids) {
        if before.has(ROOT) && !now.has(ROOT) && !self.are_kept {
            (self.permitted, self.effective) = (0, 0);
        }
        match (before.effective == ROOT, now.effective == ROOT) {
            (true, false) => self.effective = 0,
            (false, true) => self.effective = self.permitted,
            _ => {}
        }
    }

    pub fn start_program(&mut self, user: Ids) {
        self.permitted = if user.real == ROOT || user.effective == ROOT { self.bounding | self.inheritable } else { 0 };
        self.effective = if user.effective == ROOT { self.permitted } else { 0 };
        self.are_kept = false;
    }

    pub fn change(&mut self, [effective, permitted, inheritable]: [u64; 3]) -> Result<(), NotAllowed> {
        let is_within = |part: u64, whole: u64| part & !whole == 0;
        let is_allowed = is_within(permitted, self.permitted)
            && is_within(effective, permitted)
            && is_within(inheritable, self.inheritable | self.permitted);
        if !is_allowed {
            return Err(NotAllowed);
        }
        (self.effective, self.permitted, self.inheritable) = (effective, permitted, inheritable);
        Ok(())
    }

    pub fn drop_for_programs(&mut self, number: u32) -> Result<(), NotAllowed> {
        if !self.has(Capability::DropCapabilities) {
            return Err(NotAllowed);
        }
        self.bounding &= !(1 << number);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOMEONE: Ids = Ids { real: 5, effective: 5, saved: 5 };
    const ONLY_NOW: Ids = Ids { real: 0, effective: 5, saved: 0 };
    const IS_ROOT: Ids = Ids { real: 0, effective: 0, saved: 0 };

    #[test]
    fn they_leave_with_root_unless_they_are_kept() {
        let mut own = Capabilities::OF_ROOT;
        own.follow_user(IS_ROOT, ONLY_NOW);
        assert_eq!((own.effective, own.permitted), (0, ALL));
        own.follow_user(ONLY_NOW, IS_ROOT);
        assert_eq!(own, Capabilities::OF_ROOT);
        own.follow_user(IS_ROOT, SOMEONE);
        assert_eq!((own.effective, own.permitted), (0, 0));
        let mut own = Capabilities { are_kept: true, ..Capabilities::OF_ROOT };
        own.follow_user(IS_ROOT, SOMEONE);
        assert_eq!((own.effective, own.permitted), (0, ALL));
        assert_eq!(own.change([1 << 6, 1 << 6, 0]), Ok(()));
        assert!(own.has(Capability::SetGroups) && !own.has(Capability::SetUsers));
        assert_eq!(own.change([1 << 7, 1 << 7, 0]), Err(NotAllowed));
        own.start_program(SOMEONE);
        assert_eq!((own.effective, own.permitted, own.are_kept), (0, 0, false));
    }

    #[test]
    fn root_gets_back_only_what_is_bound() {
        let mut own = Capabilities::OF_ROOT;
        assert_eq!(own.drop_for_programs(25), Ok(()));
        assert!(own.has(Capability::SetClock));
        own.start_program(IS_ROOT);
        assert!(!own.has(Capability::SetClock) && own.has(Capability::Restart));
    }
}
