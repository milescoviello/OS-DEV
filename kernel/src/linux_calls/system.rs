use alloc::vec::Vec;

use super::errors::*;
use super::permissions::check_can;
use super::{Arguments, calls};
use crate::files;
use crate::files::system::hardware::RELEASE_LINE;
use crate::lock::Lock;
use crate::memory::frames;
use crate::processes::capabilities::Capability::{Administer, RaiseLimits};
use crate::processes::limits::{self, NotSet};
use crate::processes::{Process, identity};
use crate::task::thread_pointer;
use crate::{cpu, random, task, timer, user};

const LONGEST_NAME: usize = 64;

static NAME: Lock<Name> = Lock::new(Name::of(b"osdev"));
static DOMAIN: Lock<Name> = Lock::new(Name::of(b"(none)"));

#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; LONGEST_NAME],
    len: usize,
}

const HEAD_OF_LOCKS: u64 = 24;

impl Name {
    const fn of(text: &[u8]) -> Self {
        let mut bytes = [0; LONGEST_NAME];
        bytes.split_at_mut(text.len()).0.copy_from_slice(text);
        Self { bytes, len: text.len() }
    }
}

pub fn host_name() -> Vec<u8> {
    let name = *NAME.lock();
    name.bytes[..name.len].to_vec()
}

fn rename_machine(a: &Arguments, name: &Lock<Name>) -> Result<(), Errno> {
    check_can(a.process()?, Administer)?;
    let len = usize::try_from(a.int(1)).ok().filter(|&len| len <= LONGEST_NAME).ok_or(EINVAL)?;
    *name.lock() = Name::of(&a.input(0, len)?);
    Ok(())
}

fn read_log(a: &Arguments) -> Result<usize, Errno> {
    const READ_ALL: i32 = 3;
    const SIZE: i32 = 10;
    const MOST: usize = 1 << 18;
    match a.int(0) {
        READ_ALL => {
            let mut text = Vec::new();
            text.try_reserve_exact(a.len(2).min(MOST)).map_err(|_| ENOMEM)?;
            text.resize(a.len(2).min(MOST), 0);
            let len = files::read_once(b"/proc/kmsg", &mut text).map_err(|_| EIO)?;
            if user::write(a.word(1), &text[..len]) { Ok(len) } else { Err(EFAULT) }
        }
        SIZE => Ok(MOST),
        _ => Err(EINVAL),
    }
}

fn describe_system(a: &Arguments) -> Result<(), Errno> {
    const FIELD: usize = 65;
    let (name, domain) = (*NAME.lock(), *DOMAIN.lock());
    let fields: [&[u8]; 6] = [
        b"Linux",
        &name.bytes[..name.len],
        RELEASE_LINE.as_bytes().trim_ascii_end(),
        b"OS-DEV (from-scratch kernel, Linux ABI layer)",
        b"x86_64",
        &domain.bytes[..domain.len],
    ];
    let fields = fields.map(|text| {
        let mut field = [0u8; FIELD];
        field[..text.len()].copy_from_slice(text);
        field
    });
    a.write(0, fields)
}

fn describe_memory(a: &Arguments) -> Result<(), Errno> {
    let mut words = [0u64; 14];
    words[0] = timer::ms() / 1000;
    (words[4], words[5]) = (frames::bytes_of_ram(), frames::bytes_free());
    (words[10], words[13]) = (1, 1);
    a.write(0, words)
}

fn change_limit(process: Process, number: i32, limit: [u64; 2]) -> Result<(), Errno> {
    limits::set_both(process, number, limit).map_err(|reason| match reason {
        NotSet::Wrong => EINVAL,
        NotSet::TooHigh => EPERM,
    })
}

fn exchange_limit(a: &Arguments) -> Result<(), Errno> {
    let process = Process::find_or_current(a.int(0)).ok_or(ESRCH)?;
    let who = identity::of(a.process()?);
    if !who.may_look_into(&identity::of(process)) {
        return Err(EPERM);
    }
    let new = if a.has(2) { Some(a.read::<[u64; 2]>(2)?) } else { None };
    let before = limits::both(process, a.int(1)).ok_or(EINVAL)?;
    if let Some(new) = new {
        if new[1] > before[1] && !who.can(RaiseLimits) {
            return Err(EPERM);
        }
        change_limit(process, a.int(1), new)?;
    }
    a.write_if_wanted(3, before)
}

fn random_bytes(a: &Arguments) -> Result<usize, Errno> {
    const KNOWN: u64 = 7;
    if a.word(2) & !KNOWN != 0 {
        return Err(EINVAL);
    }
    let len = usize::try_from(a.signed(1)).map_err(|_| EINVAL)?;
    a.can_fill(0, len)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| ENOMEM)?;
    bytes.resize(len, 0);
    random::fill(&mut bytes);
    if user::write(a.word(0), &bytes) { Ok(len) } else { Err(EFAULT) }
}

fn cpus(a: &Arguments) -> Result<usize, Errno> {
    let len = usize::try_from(a.signed(1)).ok().filter(|&len| len >= 8).ok_or(EINVAL)?;
    let mut out = a.output(2, len)?;
    let mask = match a.int(0) {
        0 => task::own_affinity(),
        id => {
            let of_thread = |process: Process| {
                process
                    .with_tasks(|mut tasks| Iterator::find(&mut tasks, |task| task.id == id).map(|task| task.affinity))
            };
            Process::with_thread(id).and_then(of_thread).ok_or(ESRCH)?
        }
    };
    for cpu in (0..cpu::count().min(len * 8)).filter(|cpu| mask >> cpu & 1 != 0) {
        out[cpu / 8] |= 1 << (cpu % 8);
    }
    out.give(len).ok_or(EFAULT)?;
    Ok(len)
}

fn choose_cpus(a: &Arguments) -> Result<(), Errno> {
    if ![0, task::id()].contains(&a.int(0)) {
        return Err(EPERM);
    }
    let len = usize::try_from(a.signed(1)).map_err(|_| EINVAL)?.min(size_of::<u32>());
    let mask = a.input(2, len)?.iter().rev().fold(0, |mask, &byte| mask << 8 | u32::from(byte));
    (task::set_own_affinity(mask) == 0).then_some(()).ok_or(EINVAL)
}

fn whose_disk_priority(a: &Arguments) -> Result<Process, Errno> {
    const PROCESS: i32 = 1;
    const GROUP: i32 = 2;
    const USER: i32 = 3;
    match a.int(0) {
        PROCESS | GROUP if a.int(1) == 0 => a.process(),
        PROCESS => Process::with_thread(a.int(1)).ok_or(ESRCH),
        GROUP => Process::alive().find(|process| process.group() == a.int(1)).ok_or(ESRCH),
        USER => a.process(),
        _ => Err(EINVAL),
    }
}

fn set_disk_priority(a: &Arguments) -> Result<(), Errno> {
    const LEVELS: u32 = 8;
    let wanted = a.word(2) as u32;
    let (class, level) = (wanted >> 13, wanted & 0x1FFF);
    match class {
        0 if level == 0 => {}
        1 if level < LEVELS => check_can(a.process()?, Administer)?,
        2 if level < LEVELS => {}
        3 => {}
        _ => return Err(EINVAL),
    }
    whose_disk_priority(a)?.set_disk_priority(wanted);
    Ok(())
}

fn use_thread_register(a: &Arguments) -> Result<u64, Errno> {
    const SET_GS: i32 = 0x1001;
    const SET_FS: i32 = 0x1002;
    const GET_FS: i32 = 0x1003;
    const GET_GS: i32 = 0x1004;
    const IS_CPUID_ALLOWED: i32 = 0x1011;
    const ALLOW_CPUID: i32 = 0x1012;
    match a.int(0) {
        SET_GS => thread_pointer::change_second(a.word(1)).ok_or(EPERM)?,
        SET_FS => thread_pointer::change(a.word(1)).ok_or(EPERM)?,
        GET_FS => a.write(1, thread_pointer::saved())?,
        GET_GS => a.write(1, thread_pointer::saved_second())?,
        IS_CPUID_ALLOWED => return Ok(1),
        ALLOW_CPUID => return Err(ENODEV),
        _ => return Err(EINVAL),
    }
    Ok(0)
}

fn change_personality(a: &Arguments) -> Result<u64, Errno> {
    const ONLY_ASKS: u32 = u32::MAX;
    let (process, wanted) = (a.process()?, a.word(0) as u32);
    let before = process.personality();
    if wanted != ONLY_ASKS {
        process.set_personality(wanted);
    }
    Ok(before.into())
}

fn list_of_locks(a: &Arguments) -> Result<u64, Errno> {
    let (process, id) = (a.process()?, a.int(0));
    let id = if id == 0 { task::id() } else { id };
    process
        .with_tasks(|mut tasks| Iterator::find(&mut tasks, |task| task.id == id).map(|task| task.robust))
        .ok_or(ESRCH)
}

calls! {
    uname 63 |a| => describe_system(a)?;
    syslog 103 |a| => read_log(a)?;
    sethostname 170 |a| => rename_machine(a, &NAME)?;
    setdomainname 171 |a| => rename_machine(a, &DOMAIN)?;
    sysinfo 99 |a| => describe_memory(a)?;
    personality 135 |a| => change_personality(a)?;
    arch_prctl 158 |a| => use_thread_register(a)?;
    sched_setaffinity 203 |a| => choose_cpus(a)?;
    sched_getaffinity 204 |a| => cpus(a)?;
    ioprio_set 251 |a| => set_disk_priority(a)?;
    ioprio_get 252 |a| => u64::from(whose_disk_priority(a)?.disk_priority());
    set_robust_list 273 |a| => {
        if a.word(1) != HEAD_OF_LOCKS { return Err(EINVAL) };
        task::set_robust_list(a.word(0));
    };
    get_robust_list 274 |a| => { a.write(1, list_of_locks(a)?)?; a.write(2, HEAD_OF_LOCKS)? };
    getrlimit 97 |a| => a.write(1, limits::both(a.process()?, a.int(0)).ok_or(EINVAL)?)?;
    setrlimit 160 |a| => {
        let (process, new) = (a.process()?, a.read::<[u64; 2]>(1)?);
        if new[1] > limits::both(process, a.int(0)).ok_or(EINVAL)?[1] {
            check_can(process, RaiseLimits)?;
        }
        change_limit(process, a.int(0), new)?;
    };
    prlimit64 302 |a| => exchange_limit(a)?;
    getcpu 309 |a| => { a.write_if_wanted(0, cpu::this() as i32)?; a.write_if_wanted(1, 0i32)? };
    getrandom 318 |a| => random_bytes(a)?;
}
