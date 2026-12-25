use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::errors::*;
use super::record::{self, Of};
use super::{Arguments, backtrace, calls};
use crate::processes::threads::{self, NewThread};
use crate::processes::{Process, exec, fork, wait};
use crate::signals::{Outcome, Signal, groups, send};
use crate::{log, task, timer, user};

const SHARE_MEMORY: u64 = 0x100;
const THREAD: u64 = 0x1_0000;

pub static CLAUDE_STARTED_MS: AtomicU64 = AtomicU64::new(0);

fn start(a: &Arguments, new: NewThread) -> Result<i64, Errno> {
    let process = a.process()?;
    let shares_memory = new.flags & SHARE_MEMORY != 0;
    if new.stack == 0 {
        return if shares_memory { Err(ENOSYS) } else { fork::fork_here(process, a.registers).ok_or(EAGAIN) };
    }
    if new.flags & THREAD != 0 {
        return threads::start_linux(process, a.registers, &new).map(i64::from).ok_or(EAGAIN);
    }
    fork::fork_at(process, a.registers, new.stack, shares_memory).ok_or(EAGAIN)
}

fn clone(a: &Arguments) -> Result<i64, Errno> {
    let [flags, stack, id_for_parent, id_for_child, thread_pointer] = [0, 1, 2, 3, 4].map(|at| a.word(at));
    start(a, NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer })
}

fn clone_with_structure(a: &Arguments) -> Result<i64, Errno> {
    const SIZE: usize = 64;
    let words = if a.signed(1) < SIZE as i64 { Err(EINVAL) } else { a.read::<[u64; SIZE / 8]>(0).map_err(|_| EINVAL) };
    let [flags, _, id_for_child, id_for_parent, _, stack, size, thread_pointer] = words?;
    let stack = if stack == 0 { 0 } else { stack.wrapping_add(size) };
    start(a, NewThread { flags, stack, id_for_parent, id_for_child, thread_pointer })
}

fn texts(mut address: u64) -> Result<Vec<Vec<u8>>, Errno> {
    const MOST: usize = 512;
    const LONGEST: usize = 131_072;
    const ROOM: usize = MOST * 256;
    let mut texts = Vec::new();
    let mut room = ROOM;
    while address != 0 && texts.len() < MOST {
        let mut pointer = [0];
        if !user::read_words(address, &mut pointer) || pointer[0] == 0 {
            break;
        }
        let Some(text) = user::text(pointer[0], LONGEST) else { break };
        room = room.checked_sub(text.len() + 1).ok_or(E2BIG)?;
        texts.try_reserve(1).map_err(|_| ENOMEM)?;
        texts.push(text);
        address += size_of::<u64>() as u64;
    }
    Ok(texts)
}

fn execute(a: &mut Arguments) -> Result<(), Errno> {
    let (process, path) = (a.process()?, a.path(0)?);
    let (arguments, variables) = (texts(a.word(1))?, texts(a.word(2))?);
    let shown = path.bytes().escape_ascii();
    if path.bytes().windows(6).any(|part| part == b"claude") {
        CLAUDE_STARTED_MS.store(timer::ms(), Relaxed);
    }
    log!("[exec] pid {} -> {shown} ({} arguments)", process.id(), arguments.len());
    exec::linux(process, path.bytes(), arguments, variables, a.registers()).ok_or_else(|| {
        log!("[linux] pid {} could not run {shown}", process.id());
        ENOENT
    })
}

fn wait_for_child(a: &Arguments) -> Result<c_int, Errno> {
    const RETURNS: u64 = 1;
    const USAGE: usize = 144;
    if a.has(1) {
        a.can_write::<c_int>(1)?;
    }
    let id = Some(a.int(0)).filter(|&id| id > 0);
    let wanted = wait::Wanted { id, can_wait: !a.flag(2, RETURNS), stays: false };
    let Some(ended) = wait::wait(a.process()?, &wanted).map_err(|_| ECHILD)? else { return Ok(0) };
    a.write_if_wanted(1, if ended.signal != 0 { ended.signal & 0x7F } else { (ended.code & 0xFF) << 8 })?;
    if let Ok(usage) = a.output(3, USAGE) {
        usage.fill(0);
    }
    Ok(ended.id)
}

fn wait_for_details(a: &Arguments) -> Result<(), Errno> {
    const OPTIONS: c_int = 0x0100_0001;
    type Details = [c_int; 32];
    if a.has(2) {
        a.can_write::<Details>(2)?;
    }
    let ended = wait::wait_for_kind(a.process()?, a.int(0), a.int(1), a.int(3) & OPTIONS).map_err(|_| ECHILD)?;
    let mut details: Details = [0; 32];
    if let Some(ended) = &ended {
        let found = wait::details(Some(ended));
        (details[0], details[2]) = (found.si_signo, found.si_code);
        (details[4], details[6]) = (found.si_pid, found.si_status);
    }
    a.write_if_wanted(2, details)
}

fn end_thread(a: &Arguments) -> Result<(), Errno> {
    if a.process()?.main_task() == task::current() { end(a) } else { threads::exit() }
}

fn end(a: &Arguments) -> Result<(), Errno> {
    log!("[linux] guest exited with status {}", a.signed(0));
    if a.has(0) {
        record::print_recent("a non-zero exit", Of::Everyone, 20);
    }
    a.process()?.exit(a.int(0))
}

fn end_by_own_signal(a: &Arguments, process: Process, signal: c_int) -> ! {
    log!("[linux] pid {} ended by its own signal {signal}", process.id());
    record::note_fatal_signal(process.id(), signal);
    record::print_recent("the fatal signal", Of::Everyone, 0);
    backtrace::print(a.registers);
    process.end_by_signal(signal)
}

fn send_signal(a: &Arguments, signal: c_int, raise: impl FnOnce(Signal) -> Option<Outcome>) -> Result<(), Errno> {
    match raise(Signal::new(signal).ok_or(EINVAL)?).ok_or(ESRCH)? {
        Outcome::EndsTheCaller => end_by_own_signal(a, a.process()?, signal),
        _ => Ok(()),
    }
}

fn send_to(a: &Arguments, id: c_int, signal: c_int) -> Result<(), Errno> {
    if signal == 0 {
        return send::is_anyone(id).then_some(()).ok_or(ESRCH);
    }
    send_signal(a, signal, |signal| send::raise_for(id, signal))
}

fn send_to_thread(a: &Arguments, process: c_int, thread: c_int, signal: c_int) -> Result<(), Errno> {
    if signal == 0 {
        return send::is_thread(process, thread).then_some(()).ok_or(ESRCH);
    }
    let main = if process > 0 { process } else { a.process()?.id() };
    let raise_for_main = |signal| if thread == main { send::raise_for(main, signal) } else { None };
    send_signal(a, signal, |signal| send::raise_for_thread(process, thread, signal).or_else(|| raise_for_main(signal)))
}

fn compare(a: &Arguments) -> Result<c_int, Errno> {
    use crate::descriptors::programs::{path_of, sort};
    const FILES: c_int = 0;
    const OTHER_RESOURCES: core::ops::RangeInclusive<c_int> = 1..=6;
    let own = a.process()?.id();
    if a.int(0) != own || a.int(1) != own {
        return Err(EPERM);
    }
    let (first, second) = (a.int(3), a.int(4));
    match a.int(2) {
        FILES => {
            sort(first).and(sort(second)).ok_or(EBADF)?;
            let is_same_path = || path_of(first).zip(path_of(second)).is_some_and(|(a, b)| a.bytes() == b.bytes());
            Ok(if first == second || is_same_path() {
                0
            } else if first < second {
                1
            } else {
                2
            })
        }
        kind if OTHER_RESOURCES.contains(&kind) => Ok(0),
        _ => Err(EINVAL),
    }
}

calls! {
    getpid 39 |a| => a.process()?.id();
    clone 56 |a| => clone(a)?;
    fork 57 |a| => fork::fork_here(a.process()?, a.registers).ok_or(EAGAIN)?;
    vfork 58 |a| => fork::fork_here(a.process()?, a.registers).ok_or(EAGAIN)?;
    execve 59 |a| => { execute(a)?; a.registers.rax };
    exit 60 |a| => end_thread(a)?;
    wait4 61 |a| => wait_for_child(a)?;
    kill 62 |a| => send_to(a, a.int(0), a.int(1))?;
    getppid 110 |a| => a.process()?.parent();
    getpgrp 111 |a| => a.process()?.group();
    setsid 112 |_a| => groups::setsid();
    gettid 186 |_a| => task::id();
    tkill 200 |a| => send_to_thread(a, 0, a.int(0), a.int(1))?;
    set_tid_address 218 |a| => threads::set_tid_address(a.word(0));
    exit_group 231 |a| => end(a)?;
    tgkill 234 |a| => send_to_thread(a, a.int(0), a.int(1), a.int(2))?;
    waitid 247 |a| => wait_for_details(a)?;
    kcmp 312 |a| => compare(a)?;
    clone3 435 |a| => clone_with_structure(a)?;
}
