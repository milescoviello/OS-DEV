use super::errors::*;
use super::permissions::check_root;
use super::{Arguments, calls};
use crate::processes::identity::{self, Groups, Identity, Ids, NotAllowed};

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

type Part = fn(&mut Identity) -> &mut Ids;

const USER: Part = |identity| &mut identity.user;
const GROUP: Part = |identity| &mut identity.group;

fn change(a: &Arguments, part: Part, run: impl FnOnce(&mut Ids, bool) -> Result<(), NotAllowed>) -> Result<(), Errno> {
    let changed = identity::change(a.process()?, |identity| {
        let is_root = identity.is_root();
        run(part(identity), is_root)
    });
    Ok(changed?)
}

fn become_one(a: &Arguments, part: Part) -> Result<(), Errno> {
    let id = id(a.word(0) as u32)?;
    change(a, part, |ids, is_root| ids.become_one(id, is_root))
}

fn change_two(a: &Arguments, part: Part) -> Result<(), Errno> {
    let (real, effective) = (wanted(a, 0)?, wanted(a, 1)?);
    change(a, part, |ids, is_root| ids.change_two(real, effective, is_root))
}

fn change_all(a: &Arguments, part: Part) -> Result<(), Errno> {
    let ids = [wanted(a, 0)?, wanted(a, 1)?, wanted(a, 2)?];
    change(a, part, |own, is_root| own.change_all(ids, is_root))
}

fn write_all(a: &Arguments, part: Part) -> Result<(), Errno> {
    let ids = *part(&mut identity::of(a.process()?));
    for (at, id) in [ids.real, ids.effective, ids.saved].into_iter().enumerate() {
        a.write(at, id.cast_signed())?;
    }
    Ok(())
}

fn for_files(a: &Arguments, part: Part) -> Result<i32, Errno> {
    Ok(part(&mut identity::of(a.process()?)).effective.cast_signed())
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
    check_root(process)?;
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

calls! {
    getuid 102 |a| => identity::of(a.process()?).user.real.cast_signed();
    getgid 104 |a| => identity::of(a.process()?).group.real.cast_signed();
    setuid 105 |a| => become_one(a, USER)?;
    setgid 106 |a| => become_one(a, GROUP)?;
    geteuid 107 |a| => identity::of(a.process()?).user.effective.cast_signed();
    getegid 108 |a| => identity::of(a.process()?).group.effective.cast_signed();
    setreuid 113 |a| => change_two(a, USER)?;
    setregid 114 |a| => change_two(a, GROUP)?;
    getgroups 115 |a| => groups(a)?;
    setgroups 116 |a| => set_groups(a)?;
    setresuid 117 |a| => change_all(a, USER)?;
    getresuid 118 |a| => write_all(a, USER)?;
    setresgid 119 |a| => change_all(a, GROUP)?;
    getresgid 120 |a| => write_all(a, GROUP)?;
    setfsuid 122 |a| => for_files(a, USER)?;
    setfsgid 123 |a| => for_files(a, GROUP)?;
}
