use core::ffi::{c_char, c_int, c_uint};

use capi::export;

use super::{NAME, Name, bytes};
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Waiters, wait};

const SEMAPHORES: usize = 16;
pub(super) const CREATE: c_int = 0x08;
pub(super) const ONLY_NEW: c_int = 0x80;

struct Semaphore {
    /// Gone after an unlink, while programs that opened it before still use it.
    name: Option<Name<NAME>>,
    value: u32,
    owners: u32,
    waiting: Waiters,
}

static ALL: Lock<[Option<Semaphore>; SEMAPHORES]> = Lock::new([const { None }; SEMAPHORES]);

pub fn forget(task: *mut Task) {
    ALL.lock().iter_mut().flatten().for_each(|semaphore| semaphore.waiting.forget(task));
}

fn open(name: &[u8], flags: c_int, value: u32) -> Option<usize> {
    let name = Name::cut(name)?;
    let mut all = ALL.lock();
    let known = all.iter_mut().position(|slot| slot.as_ref().is_some_and(|slot| slot.name == Some(name)));
    if let Some(known) = known {
        if flags & (CREATE | ONLY_NEW) == CREATE | ONLY_NEW {
            return None;
        }
        all[known].as_mut()?.owners += 1;
        return Some(known);
    }
    if flags & CREATE == 0 {
        return None;
    }
    let slot = all.iter().position(Option::is_none)?;
    all[slot] = Some(Semaphore { name: Some(name), value, owners: 1, waiting: Waiters::new() });
    Some(slot)
}

fn change(slot: &mut Option<Semaphore>, work: impl FnOnce(&mut Semaphore)) -> Option<()> {
    let semaphore = slot.as_mut()?;
    work(semaphore);
    if semaphore.owners == 0 && semaphore.name.is_none() {
        *slot = None;
    }
    Some(())
}

fn unlink(name: &[u8]) -> Option<()> {
    let name = Name::cut(name)?;
    let mut all = ALL.lock();
    let slot = all.iter_mut().find(|slot| slot.as_ref().is_some_and(|slot| slot.name == Some(name)))?;
    change(slot, |semaphore| semaphore.name = None)
}

fn with<T>(index: c_int, work: impl FnOnce(&mut Option<Semaphore>) -> Option<T>) -> Option<T> {
    work(ALL.lock().get_mut(usize::try_from(index).ok()?)?)
}

fn take(semaphore: &mut Semaphore) -> Option<()> {
    semaphore.value = semaphore.value.checked_sub(1)?;
    Some(())
}

fn wait_for(index: c_int) -> c_int {
    let index = usize::try_from(index).unwrap_or(SEMAPHORES);
    wait(&ALL, |all| {
        let Some(semaphore) = all.get_mut(index).and_then(Option::as_mut) else { return Some(-1) };
        semaphore.waiting.leave();
        if take(semaphore).is_some() {
            return Some(0);
        }
        if semaphore.waiting.is_full() {
            return Some(-1);
        }
        semaphore.waiting.join();
        None
    })
}

fn status(result: Option<()>) -> c_int {
    if result.is_some() { 0 } else { -1 }
}

export! {
    fn sem_named_close(index: c_int) -> c_int {
        status(with(index, |slot| change(slot, |semaphore| semaphore.owners = semaphore.owners.saturating_sub(1))))
    }
    fn sem_named_wait(index: c_int) -> c_int { wait_for(index) }
    fn sem_named_trywait(index: c_int) -> c_int { status(with(index, |slot| take(slot.as_mut()?))) }
    fn sem_named_post(index: c_int) -> c_int {
        status(with(index, |slot| {
            change(slot, |semaphore| {
                semaphore.value += 1;
                semaphore.waiting.wake();
            })
        }))
    }
}

export! {
    unsafe fn sem_named_open(name: *const c_char, flags: c_int, value: c_uint) -> c_int {
        open(bytes(name), flags, value).map_or(-1, |index| index as c_int)
    }
    unsafe fn sem_named_unlink(name: *const c_char) -> c_int { status(unlink(bytes(name))) }
    unsafe fn sem_named_getvalue(index: c_int, out: *mut c_int) -> c_int {
        let value = with(index, |slot| Some(slot.as_ref()?.value));
        match (value, out.as_mut()) {
            (Some(value), Some(out)) => {
                *out = value as c_int;
                0
            }
            _ => -1,
        }
    }
}
