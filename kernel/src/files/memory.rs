use alloc::sync::Arc;
use alloc::vec::Vec;

use super::{Entry, Error, FileSystem, Kind, Path, Result, Status, Time, Times};
use crate::lock::Lock;
use crate::timer::clock_chip;

pub struct Memory;

pub static MEMORY: Memory = Memory;
static FILES: Lock<Files> = Lock::new(Files(Vec::new()));

/// The content is shared with the snapshots, and with readers that copy from it after the lock is free again.
#[derive(Clone)]
pub struct File {
    pub name: Path,
    pub content: Arc<Vec<u8>>,
    pub is_link: bool,
    modified: Time,
}

/// A removed file leaves its place to the next new one, so the order of the others stays.
struct Files(Vec<Option<File>>);

impl Files {
    fn find(&mut self, name: &Path) -> Option<&mut File> {
        self.0.iter_mut().flatten().find(|file| file.name.bytes() == name.bytes())
    }

    fn put(&mut self, file: File) -> Result<Option<File>> {
        let same =
            self.0.iter().position(|place| place.as_ref().is_some_and(|known| known.name.bytes() == file.name.bytes()));
        if let Some(index) = same.or_else(|| self.0.iter().position(Option::is_none)) {
            return Ok(self.0[index].replace(file));
        }
        self.0.try_reserve(1).map_err(|_| Error::Failed)?;
        self.0.push(Some(file));
        Ok(None)
    }
}

fn copy(parts: [&[u8]; 1], len: usize) -> Result<Arc<Vec<u8>>> {
    let mut content = Vec::new();
    content.try_reserve_exact(len).map_err(|_| Error::Failed)?;
    parts.iter().for_each(|part| content.extend_from_slice(part));
    content.resize(len, 0);
    Ok(Arc::new(content))
}

fn find(name: &Path) -> Result<File> {
    FILES.lock().find(name).cloned().ok_or(Error::Failed)
}

fn put(name: &Path, content: &[u8], is_link: bool) -> Result<()> {
    if name.bytes().is_empty() {
        return Err(Error::Failed);
    }
    let file =
        File { name: name.clone(), content: copy([content], content.len())?, is_link, modified: clock_chip::time() };
    let before = FILES.lock().put(file);
    before.map(drop)
}

pub fn part_of(content: &[u8], offset: u64, out: &mut [u8]) -> usize {
    let rest = usize::try_from(offset).ok().and_then(|offset| content.get(offset..)).unwrap_or_default();
    let len = rest.len().min(out.len());
    out[..len].copy_from_slice(&rest[..len]);
    len
}

pub fn all() -> Result<Vec<File>> {
    let mut files = Vec::new();
    loop {
        let count = FILES.lock().0.len();
        files.try_reserve(count).map_err(|_| Error::Failed)?;
        let present = FILES.lock();
        if present.0.len() <= files.capacity() {
            files.extend(present.0.iter().flatten().cloned());
            return Ok(files);
        }
    }
}

impl FileSystem for Memory {
    fn keeps_files(&self) -> bool {
        true
    }

    fn target(&self, name: &Path) -> Option<Path> {
        let file = find(name).ok().filter(|file| file.is_link)?;
        Path::new(&[&file.content]).ok()
    }

    fn read(&self, name: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        Ok(part_of(&find(name)?.content, offset, out))
    }

    fn status(&self, name: &Path, _: bool) -> Result<Status> {
        if name.bytes().is_empty() {
            return Ok(Status::new(Kind::Directory, 0o755));
        }
        let file = find(name)?;
        let kind = if file.is_link { Kind::Link } else { Kind::File };
        let (size, times) = (file.content.len() as u64, Times::all_at(file.modified));
        Ok(Status { size, times, ..Status::new(kind, 0o644) })
    }

    fn list(&self, name: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        if !name.bytes().is_empty() {
            return Err(Error::Failed);
        }
        let files = all()?;
        files.iter().all(|file| show(&Entry::new(file.name.bytes(), file.content.len() as u64)));
        Ok(())
    }

    fn write(&self, name: &Path, data: &[u8]) -> Result<usize> {
        put(name, data, false)?;
        Ok(data.len())
    }

    fn make_link(&self, name: &Path, target: &[u8]) -> Result<()> {
        put(name, target, true)
    }

    fn read_link(&self, name: &Path, out: &mut [u8]) -> Result<usize> {
        let file = find(name)?;
        if file.is_link { Ok(part_of(&file.content, 0, out)) } else { Err(Error::Failed) }
    }

    fn resize(&self, name: &Path, size: u64) -> Result<()> {
        let size = usize::try_from(size).ok().filter(|&size| size <= u32::MAX as usize).ok_or(Error::Failed)?;
        let file = find(name)?;
        if file.is_link {
            return Err(Error::Failed);
        }
        let content = copy([&file.content[..size.min(file.content.len())]], size)?;
        let mut files = FILES.lock();
        let file = files.find(name).ok_or(Error::Failed)?;
        file.modified = clock_chip::time();
        let before = core::mem::replace(&mut file.content, content);
        drop(files);
        drop(before);
        Ok(())
    }

    fn set_times(&self, name: &Path, _: Option<Time>, modified: Option<Time>) -> Result<()> {
        let mut files = FILES.lock();
        let file = files.find(name).ok_or(Error::Failed)?;
        file.modified = modified.unwrap_or(file.modified);
        Ok(())
    }

    fn remove(&self, name: &Path) -> Result<()> {
        let mut files = FILES.lock();
        let place =
            files.0.iter_mut().find(|place| place.as_ref().is_some_and(|file| file.name.bytes() == name.bytes()));
        let removed = place.ok_or(Error::Failed)?.take();
        drop(files);
        drop(removed);
        Ok(())
    }
}
