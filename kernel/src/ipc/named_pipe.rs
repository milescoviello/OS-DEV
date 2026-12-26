use super::{Name, pipe};
use crate::lock::Lock;

const NAMES: usize = 64;

type Path = Name<63>;

static ALL: Lock<[Option<(Path, usize)>; NAMES]> = Lock::new([None; NAMES]);

pub fn make(path: &[u8]) -> Option<()> {
    let path = Path::whole(path)?;
    let mut all = ALL.lock();
    if all.iter().flatten().any(|(known, _)| *known == path) {
        return Some(());
    }
    let slot = all.iter_mut().find(|slot| slot.is_none_or(|(_, pipe)| pipe::free_if_unused(pipe)))?;
    *slot = Some((path, pipe::new(true)?));
    Some(())
}

pub fn find(path: &[u8]) -> Option<usize> {
    let path = Path::whole(path)?;
    ALL.lock().iter().flatten().find(|(known, _)| *known == path).map(|(_, pipe)| *pipe)
}
