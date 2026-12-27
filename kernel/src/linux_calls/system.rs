use alloc::vec::Vec;

use super::errors::*;
use super::{Arguments, calls};
use crate::memory::frames;
use crate::task::thread_pointer;
use crate::{cpu, descriptors, mappings, processes, random, task, timer, user};

fn describe_system(a: &Arguments) -> Result<(), Errno> {
    const FIELD: usize = 65;
    const FIELDS: [&[u8]; 6] =
        [b"Linux", b"osdev", b"6.1.0", b"OS-DEV (from-scratch kernel, Linux ABI layer)", b"x86_64", b"(none)"];
    let fields = FIELDS.map(|text| {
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

fn limit(a: &Arguments) -> Result<(), Errno> {
    const NO_LIMIT: u64 = u64::MAX;
    let limit = match a.int(1) {
        3 => mappings::STACK.end - mappings::STACK.start,
        6 => processes::MOST as u64,
        7 => descriptors::MOST as u64,
        _ => NO_LIMIT,
    };
    a.write_if_wanted(3, [limit; 2])
}

fn random_bytes(a: &Arguments) -> Result<usize, Errno> {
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
    let mask = task::own_affinity();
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

fn use_thread_register(a: &Arguments) -> Result<(), Errno> {
    const SET_GS: i32 = 0x1001;
    const SET_FS: i32 = 0x1002;
    const GET_FS: i32 = 0x1003;
    const GET_GS: i32 = 0x1004;
    match a.int(0) {
        SET_GS => thread_pointer::change_second(a.word(1)).ok_or(EPERM),
        SET_FS => thread_pointer::change(a.word(1)).ok_or(EPERM),
        GET_FS => a.write(1, thread_pointer::saved()),
        GET_GS => a.write(1, thread_pointer::saved_second()),
        _ => Err(EINVAL),
    }
}

fn change_process(a: &Arguments) {
    const SET_NAME: i32 = 15;
    if let (SET_NAME, Ok(name)) = (a.int(0), a.text(1)) {
        task::rename(&name);
    }
}

fn no_ids(a: &Arguments) {
    for at in 0..3 {
        // The ones that the program does not want are null.
        _ = a.write_if_wanted(at, 0i32);
    }
}

/// Version 1 has one word for each of the three sets, the later ones have two.
fn capability_bytes(a: &Arguments) -> Result<usize, Errno> {
    const FIRST: u32 = 0x1998_0330;
    const SECOND: u32 = 0x2007_1026;
    const THIRD: u32 = 0x2008_0522;
    const SET: usize = 3 * size_of::<u32>();
    let head = a.input(0, 2 * size_of::<u32>())?;
    match head.first_chunk().map(|version| u32::from_le_bytes(*version)) {
        Some(FIRST) => Ok(SET),
        Some(SECOND | THIRD) => Ok(2 * SET),
        _ => {
            a.write(0, THIRD as i32)?;
            Err(EINVAL)
        }
    }
}

/// Nothing here asks for a capability, so no program has any, and a program can only give up what it does not have.
fn print_capabilities(a: &Arguments) -> Result<(), Errno> {
    let len = match capability_bytes(a) {
        Err(EINVAL) if a.word(1) == 0 => return Ok(()),
        len => len?,
    };
    if a.word(1) == 0 || user::write(a.word(1), &[0; 24][..len]) { Ok(()) } else { Err(EFAULT) }
}

fn set_capabilities(a: &Arguments) -> Result<(), Errno> {
    let wanted = a.input(1, capability_bytes(a)?)?;
    wanted.iter().all(|&byte| byte == 0).then_some(()).ok_or(EPERM)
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

calls! {
    uname 63 |a| => describe_system(a)?;
    sysinfo 99 |a| => describe_memory(a)?;
    getuid 102 |_a| => ();
    getgid 104 |_a| => ();
    geteuid 107 |_a| => ();
    getegid 108 |_a| => ();
    getresuid 118 |a| => no_ids(a);
    getresgid 120 |a| => no_ids(a);
    capget 125 |a| => print_capabilities(a)?;
    capset 126 |a| => set_capabilities(a)?;
    personality 135 |a| => change_personality(a)?;
    getpriority 140 |_a| => 20;
    setpriority 141 |_a| => ();
    sched_setparam 142 |_a| => ();
    sched_getparam 143 |a| => a.write_if_wanted(1, 0i32)?;
    sched_setscheduler 144 |_a| => ();
    sched_getscheduler 145 |_a| => ();
    prctl 157 |a| => change_process(a);
    arch_prctl 158 |a| => use_thread_register(a)?;
    sched_setaffinity 203 |a| => choose_cpus(a)?;
    sched_getaffinity 204 |a| => cpus(a)?;
    ioprio_set 251 |_a| => ();
    ioprio_get 252 |_a| => 2 << 13 | 4;
    set_robust_list 273 |_a| => ();
    prlimit64 302 |a| => limit(a)?;
    getcpu 309 |a| => { a.write_if_wanted(0, cpu::this() as i32)?; a.write_if_wanted(1, 0i32)? };
    getrandom 318 |a| => random_bytes(a)?;
}
