use super::{Entry, Error, FileSystem, Path, Result, Status};
use crate::lock::Lock;

const REMOVED: &[u8] = b".wh.";

pub struct Overlay;

#[derive(Clone)]
struct Layers {
    lower: Path,
    upper: Path,
}

pub static OVERLAY: Overlay = Overlay;
static LAYERS: Lock<Option<Layers>> = Lock::new(None);

impl Layers {
    fn current() -> Result<Self> {
        LAYERS.lock().clone().ok_or(Error::Failed)
    }

    fn in_upper(&self, name: &Path) -> Result<Path> {
        Path::inside(self.upper.bytes(), name.bytes())
    }

    fn in_lower(&self, name: &Path) -> Result<Path> {
        Path::inside(self.lower.bytes(), name.bytes())
    }

    /// A file of the lower layer stays when it is removed. One of this name in the upper layer hides it.
    fn removed_mark(&self, name: &Path) -> Result<Path> {
        Path::inside(self.upper.bytes(), Path::new(&[REMOVED, name.bytes()])?.bytes())
    }

    fn is_removed(&self, name: &Path) -> Result<bool> {
        Ok(super::read_at(self.removed_mark(name)?.bytes(), 0, &mut [0]).is_ok())
    }
}

pub fn mount(lower: &[u8], upper: &[u8]) {
    let path = |path: &[u8]| Path::new(&[path]).ok().filter(|_| !path.is_empty());
    *LAYERS.lock() = path(lower).zip(path(upper)).map(|(lower, upper)| Layers { lower, upper });
}

pub fn is_mounted() -> bool {
    LAYERS.lock().is_some()
}

impl FileSystem for Overlay {
    fn read(&self, name: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        let layers = Layers::current()?;
        if layers.is_removed(name)? {
            return Err(Error::Failed);
        }
        super::read_at(layers.in_upper(name)?.bytes(), offset, out)
            .or_else(|_| super::read_at(layers.in_lower(name)?.bytes(), offset, out))
    }

    fn status(&self, name: &Path, follows: bool) -> Result<Status> {
        let layers = Layers::current()?;
        if layers.is_removed(name)? {
            return Err(Error::Failed);
        }
        super::status(layers.in_upper(name)?.bytes(), follows)
            .or_else(|_| super::status(layers.in_lower(name)?.bytes(), follows))
            .map(|(status, _)| status)
    }

    fn list(&self, name: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        let layers = Layers::current()?;
        let mut wants_more = true;
        super::list(layers.in_upper(name)?.bytes(), &mut |entry| {
            wants_more = entry.name.starts_with(REMOVED) || show(entry);
            wants_more
        })?;
        if !wants_more {
            return Ok(());
        }
        super::list(layers.in_lower(name)?.bytes(), &mut |entry| {
            let is_hidden = Path::new(&[entry.name]).and_then(|entry| {
                let is_above = super::status(layers.in_upper(&entry)?.bytes(), false).is_ok();
                Ok(is_above || layers.is_removed(&entry)?)
            });
            is_hidden.unwrap_or(false) || show(entry)
        })
    }

    fn write(&self, name: &Path, data: &[u8]) -> Result<usize> {
        let layers = Layers::current()?;
        let len = super::write(layers.in_upper(name)?.bytes(), data)?;
        _ = super::remove(layers.removed_mark(name)?.bytes());
        Ok(len)
    }

    fn remove(&self, name: &Path) -> Result<()> {
        let layers = Layers::current()?;
        _ = super::remove(layers.in_upper(name)?.bytes());
        super::write(layers.removed_mark(name)?.bytes(), b"x").map(|_| ())
    }

    fn keeps_files(&self) -> bool {
        true
    }
}
