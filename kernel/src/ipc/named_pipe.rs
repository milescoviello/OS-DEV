use core::ffi::{c_char, c_int};

use capi::export;

use super::{Name, bytes, pipe};
use crate::lock::Lock;

const NAMES: usize = 16;

type Path = Name<63>;

static ALL: Lock<[Option<(Path, usize)>; NAMES]> = Lock::new([None; NAMES]);

fn make(path: &[u8]) -> Option<()> {
    let path = Path::whole(path)?;
    let mut all = ALL.lock();
    if all.iter().flatten().any(|(known, _)| *known == path) {
        return Some(());
    }
    let slot = all.iter_mut().find(|slot| slot.is_none())?;
    *slot = Some((path, pipe::new(true)?));
    Some(())
}

fn find(path: &[u8]) -> Option<usize> {
    let path = Path::whole(path)?;
    ALL.lock().iter().flatten().find(|(known, _)| *known == path).map(|(_, pipe)| *pipe)
}

export! {
    unsafe fn fifo_make(path: *const c_char) -> c_int { if make(bytes(path)).is_some() { 0 } else { -1 } }
    unsafe fn fifo_pipe(path: *const c_char) -> c_int { find(bytes(path)).map_or(-1, |pipe| pipe as c_int) }
}
