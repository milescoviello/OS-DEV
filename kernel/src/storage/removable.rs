use crate::lock::TaskLock;
use crate::task::sleep_ms;

pub const MOST: usize = 4;

struct Known<D, I> {
    disk: D,
    identity: I,
    is_there: bool,
    is_awaited: bool,
}

/// Disks that can be pulled out. One that comes back gets its place again, so what is open on it stays open. A place is
/// never given to another disk, because a volume of the one that is gone can still be in use.
pub struct Removable<D, I>([TaskLock<Option<Known<D, I>>>; MOST]);

impl<D, I: PartialEq> Removable<D, I> {
    pub const fn new() -> Self {
        Self([const { TaskLock::new(None) }; MOST])
    }

    fn place_for(&self, identity: &I) -> Option<usize> {
        let is_it = |known: &Known<D, I>| !known.is_there && known.identity == *identity;
        let mut places = self.0.iter();
        let own = places.position(|place| place.lock().as_ref().is_some_and(is_it));
        own.or_else(|| self.0.iter().position(|place| place.lock().is_none()))
    }

    pub fn add(&self, identity: I, open: impl FnOnce(usize) -> Option<D>) -> Option<usize> {
        let index = self.place_for(&identity)?;
        let disk = open(index)?;
        *self.0[index].lock() = Some(Known { disk, identity, is_there: true, is_awaited: true });
        Some(index)
    }

    pub fn remove(&self, is_it: impl Fn(&D) -> bool) -> Option<usize> {
        self.0.iter().position(|place| {
            let mut place = place.lock();
            let known = place.as_mut().filter(|known| known.is_there && is_it(&known.disk));
            known.map(|known| known.is_there = false).is_some()
        })
    }

    fn is_there(&self, index: usize) -> bool {
        self.0[index].lock().as_ref().is_some_and(|known| known.is_there)
    }

    pub fn look<T>(&self, index: usize, run: impl FnOnce(&D) -> T) -> Option<T> {
        self.0.get(index)?.lock().as_ref().map(|known| run(&known.disk))
    }

    /// A plug that is pulled by mistake is soon back, and until then nothing on the disk is lost. A command that was on
    /// its way fails before anybody says that the disk is gone.
    pub fn run<T>(&self, index: usize, mut run: impl FnMut(&mut D) -> Option<T>) -> Option<T> {
        const MOST_LOOKS: usize = 300;
        const LOOK_AGAIN_MS: u64 = 100;
        const TOLD_AFTER_MS: u64 = 500;
        let place = self.0.get(index)?;
        for _ in 0..MOST_LOOKS {
            let mut known = place.lock();
            let disk = known.as_mut()?;
            if disk.is_there {
                disk.is_awaited = true;
                let result = run(&mut disk.disk);
                drop(known);
                if result.is_some() {
                    return result;
                }
                sleep_ms(TOLD_AFTER_MS);
                if self.is_there(index) {
                    return None;
                }
            } else if disk.is_awaited {
                drop(known);
                sleep_ms(LOOK_AGAIN_MS);
            } else {
                return None;
            }
        }
        let mut known = place.lock();
        let known = known.as_mut()?;
        known.is_awaited = known.is_there;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_comes_back_gets_its_place_again() {
        let disks: Removable<u32, &str> = Removable::new();
        assert_eq!(disks.add("one", |_| Some(1)), Some(0));
        assert_eq!(disks.add("two", |_| Some(2)), Some(1));
        assert_eq!(disks.add("one", |_| Some(3)), Some(2), "two disks can say the same about themselves");
        assert_eq!(disks.remove(|&disk| disk == 2), Some(1));
        assert_eq!(disks.remove(|&disk| disk == 2), None);
        assert_eq!(disks.add("two", |index| (index == 1).then_some(4)), Some(1));
        assert_eq!(disks.look(1, |&disk| disk), Some(4));
        assert_eq!(disks.remove(|&disk| disk == 1), Some(0));
        assert_eq!(disks.add("other", |_| Some(5)), Some(3));
        assert_eq!(disks.add("another", |_| Some(6)), None);
    }
}
