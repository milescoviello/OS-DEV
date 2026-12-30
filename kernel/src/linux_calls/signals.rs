use core::ffi::c_int;

use super::descriptors::set_flags;
use super::errors::*;
use super::files::{CLOSE_AT_EXEC, DO_NOT_WAIT};
use super::time::{Time, end_of_wait};
use super::{Arguments, calls};
use crate::descriptors::process_of;
use crate::descriptors::programs::{path_of, read_signals, sort};
use crate::processes::{Process, identity};
use crate::signals::{self, Ended, Outcome, Sent, Signal, send, settings};
use crate::{task, user};

const SET: c_int = 2;
const CHANGE_NOTHING: c_int = 3;

/// The kernel gives signal 1 the bit 1 and signal 64 the bit 0. Linux starts with bit 0.
pub fn own_mask(linux: u64) -> u64 {
    linux.rotate_left(1)
}

pub fn linux_mask(own: u64) -> u64 {
    own.rotate_right(1)
}

fn check_size_of_set(a: &Arguments, at: usize) -> Result<(), Errno> {
    if a.word(at) == size_of::<u64>() as u64 { Ok(()) } else { Err(EINVAL) }
}

fn change_action(a: &Arguments) -> Result<(), Errno> {
    check_size_of_set(a, 3)?;
    const KILL: c_int = 9;
    const STOP: c_int = 19;
    let number = a.int(0);
    let signal = Signal::new(number).filter(|_| !matches!(number, KILL | STOP)).ok_or(EINVAL)?;
    let process = a.process()?;
    if a.has(2) {
        let (before, restorer) = settings::action_and_restorer(process, signal);
        a.write(2, [before.handler, before.flags.into(), restorer, linux_mask(before.blocks)])?;
    }
    if a.has(1) {
        let [handler, flags, restorer, blocks] = a.read::<[u64; 4]>(1)?;
        settings::set_action(number, handler, restorer, flags as u32, Some(own_mask(blocks)));
    }
    Ok(())
}

fn change_mask(a: &Arguments) -> Result<(), Errno> {
    check_size_of_set(a, 3)?;
    a.write_if_wanted(2, linux_mask(settings::change_mask(CHANGE_NOTHING, 0)))?;
    if a.has(1) {
        let mask = a.read::<u64>(1)?;
        let how = Some(a.int(0)).filter(|how| (0..=SET).contains(how)).ok_or(EINVAL)?;
        settings::change_mask(how, own_mask(mask));
    }
    Ok(())
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Stack {
    start: u64,
    flags: c_int,
    unused: c_int,
    size: u64,
}

// SAFETY: a structure of numbers without gaps.
unsafe impl crate::native_calls::Plain for Stack {}

fn change_stack(a: &Arguments) -> Result<(), Errno> {
    const IN_USE: c_int = 1;
    const DISABLED: c_int = 2;
    const DISARMS_ITSELF: c_int = c_int::MIN;
    const SMALLEST: u64 = 2048;
    // SAFETY: the running task stays while it runs.
    let task = unsafe { &mut *task::current() };
    let (start, size) = (task.sig_alt_base, task.sig_alt_size);
    let is_in_use = size != 0 && a.registers.rsp.wrapping_sub(start).wrapping_sub(1) < size;
    let new = if a.has(0) { Some(a.read::<Stack>(0)?) } else { None };
    if let Some(new) = new {
        (task.sig_alt_base, task.sig_alt_size) = match new.flags & !DISARMS_ITSELF {
            _ if is_in_use => return Err(EPERM),
            DISABLED => (0, 0),
            0 | IN_USE if new.size < SMALLEST => return Err(ENOMEM),
            0 | IN_USE => (new.start, new.size),
            _ => return Err(EINVAL),
        };
    }
    let flags = match size {
        0 => DISABLED,
        _ if is_in_use => IN_USE,
        _ => 0,
    };
    a.write_if_wanted(1, Stack { start, flags, unused: 0, size })
}

pub fn with_mask<T>(
    a: &mut Arguments,
    mask_at: usize,
    wait: impl FnOnce(&Arguments) -> Result<T, Errno>,
) -> Result<T, Errno> {
    let address = a.word(mask_at);
    with_mask_from(a, address, wait)
}

pub fn with_mask_from<T>(
    a: &mut Arguments,
    address: u64,
    wait: impl FnOnce(&Arguments) -> Result<T, Errno>,
) -> Result<T, Errno> {
    if address == 0 {
        return wait(a);
    }
    let mut mask = [0; 8];
    user::read(address, &mut mask).then_some(()).ok_or(EFAULT)?;
    let before = settings::change_mask(SET, own_mask(u64::from_le_bytes(mask)));
    let result = wait(a);
    if matches!(result, Err(EINTR)) {
        signals::deliver_then_mask(a.registers(), before);
    } else {
        settings::change_mask(SET, before);
    }
    result
}

fn wait_with_mask(a: &mut Arguments) -> Result<(), Errno> {
    check_size_of_set(a, 1)?;
    let mask = a.read::<u64>(0)?;
    signals::wait_with_mask(a.registers(), own_mask(mask));
    Err(EINTR)
}

const INFO_WORDS: usize = 16;

fn wait_for_any(a: &Arguments) -> Result<c_int, Errno> {
    check_size_of_set(a, 3)?;
    let wanted = own_mask(a.read::<u64>(0)?);
    let end = a.has(2).then(|| end_of_wait(a.read::<Time>(2)?, false, false)).transpose()?;
    let Sent { signal, code, value, who, .. } = signals::wait_for_any(wanted, end).map_err(|ended| match ended {
        Ended::TooLate => EAGAIN,
        Ended::Interrupted => EINTR,
    })?;
    let mut info = [0u64; INFO_WORDS];
    (info[0], info[1]) = (signal.number() as u64, u64::from(code.cast_unsigned()));
    (info[2], info[3]) = (who, value);
    a.write_if_wanted(1, info)?;
    Ok(signal.number())
}

/// Only the kernel itself may send what looks as if it came from the kernel.
fn send_with_info(a: &Arguments, process: c_int, thread: Option<c_int>, at: usize) -> Result<(), Errno> {
    let own = a.process()?;
    let signal = Signal::new(a.int(at)).ok_or(EINVAL)?;
    let info = a.read::<[u64; INFO_WORDS]>(at + 1)?;
    let code = info[1] as u32 as c_int;
    let to = Process::find(process).or_else(|| Process::with_thread(process)).ok_or(ESRCH)?;
    if !identity::of(own).may_signal(&identity::of(to)) || code >= 0 && to != own {
        return Err(EPERM);
    }
    let sent = Sent { signal, code, who: info[2], value: info[3], for_thread: None };
    let is_sent = match thread {
        Some(thread) => send::send_to_thread_with_value(to, thread, sent),
        None => send::send_with_value(to, sent),
    };
    is_sent.ok_or(EAGAIN)
}

/// An open directory in `/proc` stands for its process too.
fn process_of_directory(number: c_int) -> Option<c_int> {
    let path = path_of(number)?;
    let name = path.bytes().strip_prefix(b"/proc/")?;
    if name == b"self" { Process::current().map(Process::id) } else { str::from_utf8(name).ok()?.parse().ok() }
}

fn send_by_descriptor(a: &Arguments) -> Result<(), Errno> {
    if a.has(3) {
        return Err(EINVAL);
    }
    let id = process_of(a.int(0)).or_else(|| process_of_directory(a.int(0))).ok_or(EBADF)?;
    let to = Process::find(id).filter(|process| !process.has_ended()).ok_or(ESRCH)?;
    if !identity::of(a.process()?).may_signal(&identity::of(to)) {
        return Err(EPERM);
    }
    if a.has(2) {
        return send_with_info(a, id, None, 1);
    }
    match a.int(1) {
        0 => Ok(()),
        number => {
            let signal = Signal::new(number).ok_or(EINVAL)?;
            if send::raise(to, Sent::by(a.process()?, signal, Sent::BY_PROGRAM)) == Outcome::EndsTheCaller {
                to.end_by_signal(number);
            }
            Ok(())
        }
    }
}

/// The flags have the numbers of the ones of `open`.
fn read_by_descriptor(a: &Arguments, flags: u64) -> Result<c_int, Errno> {
    const NEW: c_int = -1;
    check_size_of_set(a, 2)?;
    if flags & !(DO_NOT_WAIT | CLOSE_AT_EXEC) != 0 {
        return Err(EINVAL);
    }
    let wanted = own_mask(a.read::<u64>(1)?);
    let number = Some(a.int(0)).filter(|&number| number != NEW);
    if let Some(number) = number {
        sort(number).ok_or(EBADF)?;
    }
    let made = read_signals(number, wanted).ok_or(if number.is_some() { EINVAL } else { EMFILE })?;
    set_flags(made, flags);
    Ok(made)
}

calls! {
    rt_sigaction 13 |a| => change_action(a)?;
    rt_sigprocmask 14 |a| => change_mask(a)?;
    rt_sigreturn 15 |a| => { signals::leave_handler(a.registers()); a.registers.rax };
    pause 34 waits |a| => { signals::wait_for_one(a.registers()); Err::<(), _>(EINTR)? };
    rt_sigpending 127 |a| => a.write(0, linux_mask(settings::all_pending()))?;
    rt_sigtimedwait 128 waits |a| => wait_for_any(a)?;
    rt_sigqueueinfo 129 |a| => send_with_info(a, a.int(0), None, 1)?;
    rt_tgsigqueueinfo 297 |a| => send_with_info(a, a.int(0), Some(a.int(1)), 2)?;
    rt_sigsuspend 130 waits |a| => wait_with_mask(a)?;
    sigaltstack 131 |a| => change_stack(a)?;
    pidfd_send_signal 424 |a| => send_by_descriptor(a)?;
    signalfd 282 |a| => read_by_descriptor(a, 0)?;
    signalfd4 289 |a| => read_by_descriptor(a, a.word(3))?;
}
