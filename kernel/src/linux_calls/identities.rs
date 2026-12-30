use core::ffi::c_int;

use super::errors::*;
use super::permissions::check_can;
use super::{Arguments, calls};
use crate::processes::Process;
use crate::processes::capabilities::Capability::SetGroups;
use crate::processes::identity::{self, Groups, Ids, NotAllowed};

impl From<NotAllowed> for Errno {
    fn from(_: NotAllowed) -> Self {
        EPERM
    }
}

/// The disks have two bytes for the owner of a file.
fn id(number: u32) -> Result<u32, Errno> {
    u16::try_from(number).map(u32::from).map_err(|_| EINVAL)
}

fn wanted(a: &Arguments, at: usize) -> Result<Option<u32>, Errno> {
    const NOT_CHANGED: u32 = u32::MAX;
    match a.word(at) as u32 {
        NOT_CHANGED => Ok(None),
        number => id(number).map(Some),
    }
}

#[derive(Clone, Copy)]
enum Part {
    User,
    Group,
}

fn ids(a: &Arguments, part: Part) -> Result<Ids, Errno> {
    let identity = identity::of(a.process()?);
    Ok(match part {
        Part::User => identity.user,
        Part::Group => identity.group,
    })
}

fn change(a: &Arguments, part: Part, run: impl FnOnce(&mut Ids, bool) -> Result<(), NotAllowed>) -> Result<(), Errno> {
    let changed = identity::change(a.process()?, |identity| match part {
        Part::User => identity.change_user(run),
        Part::Group => {
            let is_allowed = identity.can(SetGroups);
            run(&mut identity.group, is_allowed)
        }
    });
    Ok(changed?)
}

fn become_one(a: &Arguments, part: Part) -> Result<(), Errno> {
    let id = id(a.word(0) as u32)?;
    change(a, part, |ids, is_allowed| ids.become_one(id, is_allowed))
}

fn change_two(a: &Arguments, part: Part) -> Result<(), Errno> {
    let (real, effective) = (wanted(a, 0)?, wanted(a, 1)?);
    change(a, part, |ids, is_allowed| ids.change_two(real, effective, is_allowed))
}

fn change_all(a: &Arguments, part: Part) -> Result<(), Errno> {
    let ids = [wanted(a, 0)?, wanted(a, 1)?, wanted(a, 2)?];
    change(a, part, |own, is_allowed| own.change_all(ids, is_allowed))
}

fn write_all(a: &Arguments, part: Part) -> Result<(), Errno> {
    let ids = ids(a, part)?;
    for (at, id) in [ids.real, ids.effective, ids.saved].into_iter().enumerate() {
        a.write(at, id.cast_signed())?;
    }
    Ok(())
}

fn for_files(a: &Arguments, part: Part) -> Result<i32, Errno> {
    Ok(ids(a, part)?.effective.cast_signed())
}

fn groups(a: &Arguments) -> Result<usize, Errno> {
    let groups = identity::of(a.process()?).groups;
    let (all, room) = (groups.all(), usize::try_from(a.int(0)).map_err(|_| EINVAL)?);
    if room == 0 {
        return Ok(all.len());
    }
    if room < all.len() {
        return Err(EINVAL);
    }
    let mut out = a.output(1, size_of_val(all))?;
    out.as_chunks_mut().0.iter_mut().zip(all).for_each(|(place, id)| *place = id.to_le_bytes());
    out.give(size_of_val(all)).ok_or(EFAULT)?;
    Ok(all.len())
}

fn set_groups(a: &Arguments) -> Result<(), Errno> {
    let process = a.process()?;
    check_can(process, SetGroups)?;
    let len = a.len(0).checked_mul(size_of::<u32>()).filter(|_| a.len(0) <= identity::MOST_GROUPS).ok_or(EINVAL)?;
    let bytes = a.input(1, len)?;
    let mut ids = [0; identity::MOST_GROUPS];
    for (place, bytes) in ids.iter_mut().zip(bytes.as_chunks().0) {
        *place = id(u32::from_le_bytes(*bytes))?;
    }
    let groups = Groups::new(&ids[..a.len(0)]).ok_or(EINVAL)?;
    identity::change(process, |identity| identity.groups = groups);
    Ok(())
}

fn words_of_capabilities(a: &Arguments) -> Result<usize, Errno> {
    const FIRST: c_int = 0x1998_0330;
    const SECOND: c_int = 0x2007_1026;
    const THIRD: c_int = 0x2008_0522;
    match a.read::<c_int>(0)? {
        FIRST => Ok(1),
        SECOND | THIRD => Ok(2),
        _ => {
            a.write(0, THIRD)?;
            Err(EINVAL)
        }
    }
}

fn capabilities(a: &Arguments) -> Result<(), Errno> {
    let words = match words_of_capabilities(a) {
        Err(EINVAL) if !a.has(1) => return Ok(()),
        words => words?,
    };
    let [_, id] = a.read::<[c_int; 2]>(0)?;
    if id < 0 {
        return Err(EINVAL);
    }
    let own = identity::of(Process::find_or_current(id).ok_or(ESRCH)?).capabilities;
    let halves = |shift: u32| [own.effective, own.permitted, own.inheritable].map(|set| (set >> shift) as u32 as c_int);
    match words {
        _ if !a.has(1) => Ok(()),
        1 => a.write(1, halves(0)),
        _ => a.write(1, [halves(0), halves(32)]),
    }
}

fn set_capabilities(a: &Arguments) -> Result<(), Errno> {
    let has_two = words_of_capabilities(a)? == 2;
    let [_, id] = a.read::<[c_int; 2]>(0)?;
    if id != 0 && id != a.process()?.id() {
        return Err(EPERM);
    }
    let low = a.read::<[c_int; 3]>(1)?;
    let [_, high] = if has_two { a.read::<[[c_int; 3]; 2]>(1)? } else { [low, [0; 3]] };
    let set = |at: usize| u64::from(low[at].cast_unsigned()) | u64::from(high[at].cast_unsigned()) << 32;
    let sets = [0, 1, 2].map(set);
    Ok(identity::change(a.process()?, |identity| identity.capabilities.change(sets))?)
}

calls! {
    capget 125 |a| => capabilities(a)?;
    capset 126 |a| => set_capabilities(a)?;
    getuid 102 |a| => identity::of(a.process()?).user.real.cast_signed();
    getgid 104 |a| => identity::of(a.process()?).group.real.cast_signed();
    setuid 105 |a| => become_one(a, Part::User)?;
    setgid 106 |a| => become_one(a, Part::Group)?;
    geteuid 107 |a| => identity::of(a.process()?).user.effective.cast_signed();
    getegid 108 |a| => identity::of(a.process()?).group.effective.cast_signed();
    setreuid 113 |a| => change_two(a, Part::User)?;
    setregid 114 |a| => change_two(a, Part::Group)?;
    getgroups 115 |a| => groups(a)?;
    setgroups 116 |a| => set_groups(a)?;
    setresuid 117 |a| => change_all(a, Part::User)?;
    getresuid 118 |a| => write_all(a, Part::User)?;
    setresgid 119 |a| => change_all(a, Part::Group)?;
    getresgid 120 |a| => write_all(a, Part::Group)?;
    setfsuid 122 |a| => for_files(a, Part::User)?;
    setfsgid 123 |a| => for_files(a, Part::Group)?;
}
