use core::ffi::c_int;

use super::descriptors::set_flags;
use super::errors::*;
use super::files::{CLOSE_AT_EXEC, DO_NOT_WAIT};
use super::{Arguments, calls};
use crate::descriptors::programs::read_signals;
use crate::signals::{self, Signal, settings};
use crate::{task, user};

const SET: c_int = 2;
const CHANGE_NOTHING: c_int = 3;

/// The kernel gives signal 1 the bit 1, and Linux the bit 0.
fn own_mask(linux: u64) -> u64 {
    linux << 1
}

fn linux_mask(own: u64) -> u64 {
    own >> 1
}

fn change_action(a: &Arguments) -> Result<(), Errno> {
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
    let mask = a.read::<u64>(0)?;
    signals::wait_with_mask(a.registers(), own_mask(mask));
    Err(EINTR)
}

/// The flags have the numbers of the ones of `open`.
fn read_by_descriptor(a: &Arguments, flags: u64) -> Result<c_int, Errno> {
    let wanted = own_mask(a.read::<u64>(1)?);
    let number = Some(a.int(0)).filter(|&number| number >= 0);
    let made = read_signals(number, wanted).ok_or(if number.is_some() { EINVAL } else { EMFILE })?;
    set_flags(made, flags & (DO_NOT_WAIT | CLOSE_AT_EXEC));
    Ok(made)
}

calls! {
    rt_sigaction 13 |a| => change_action(a)?;
    rt_sigprocmask 14 |a| => change_mask(a)?;
    rt_sigreturn 15 |a| => { signals::leave_handler(a.registers()); a.registers.rax };
    pause 34 waits |a| => { signals::wait_for_one(a.registers()); Err::<(), _>(EINTR)? };
    rt_sigpending 127 |a| => a.write(0, linux_mask(settings::all_pending()))?;
    rt_sigsuspend 130 waits |a| => wait_with_mask(a)?;
    sigaltstack 131 |a| => change_stack(a)?;
    signalfd 282 |a| => read_by_descriptor(a, 0)?;
    signalfd4 289 |a| => read_by_descriptor(a, a.word(3))?;
}
