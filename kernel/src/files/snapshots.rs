use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::memory::{self, File, part_of};
use super::system::window::Window;
use super::{Error, FileSystem, Kind, Path, Result, Status};
use crate::lock::Lock;

const MOST: usize = 4;

pub struct Snapshots;

pub static SNAPSHOTS: Snapshots = Snapshots;
static TAKEN: Lock<[Option<Vec<File>>; MOST]> = Lock::new([const { None }; MOST]);

fn take() -> Result<()> {
    let files = memory::all()?;
    let mut taken = TAKEN.lock();
    *taken.iter_mut().find(|place| place.is_none()).ok_or(Error::Failed)? = Some(files);
    Ok(())
}

fn number(digits: &[u8]) -> Option<usize> {
    let digits = core::str::from_utf8(digits).ok()?;
    digits.parse().ok().filter(|&number| number < MOST)
}

fn drop_one(command: &[u8]) -> Result<()> {
    let digits = command.trim_ascii_start();
    let end = digits.iter().position(|digit| !digit.is_ascii_digit()).unwrap_or(digits.len());
    let number = number(&digits[..end]).ok_or(Error::Failed)?;
    let dropped = TAKEN.lock()[number].take();
    dropped.map(drop).ok_or(Error::Failed)
}

fn print(out: &mut impl Write) -> fmt::Result {
    let counts = TAKEN.lock().each_ref().map(|files| files.as_ref().map(Vec::len));
    writeln!(out, "  GEN  FILES")?;
    for (number, count) in counts.iter().enumerate().filter_map(|(number, count)| Some((number, (*count)?))) {
        writeln!(out, "  {number}    {count}")?;
    }
    if counts.iter().all(Option::is_none) {
        writeln!(out, "  (none — echo create > /snap/ctl)")?;
    }
    Ok(())
}

impl FileSystem for Snapshots {
    fn read(&self, name: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        if name.bytes().is_empty() {
            return Ok(Window::fill(offset, out, print));
        }
        let slash = name.bytes().iter().position(|&byte| byte == b'/').ok_or(Error::Failed)?;
        let (number, file) = (number(&name.bytes()[..slash]).ok_or(Error::Failed)?, &name.bytes()[slash + 1..]);
        let find = |files: &Vec<File>| files.iter().find(|known| known.name.bytes() == file).cloned();
        let found = TAKEN.lock()[number].as_ref().and_then(find);
        Ok(part_of(&found.ok_or(Error::Failed)?.content, offset, out))
    }

    fn status(&self, name: &Path, _: bool) -> Result<Status> {
        if name.bytes().is_empty() { Ok(Status::new(Kind::Directory, 0o755)) } else { Err(Error::Failed) }
    }

    fn write(&self, name: &Path, data: &[u8]) -> Result<usize> {
        match (name.bytes(), data) {
            (b"ctl", [b'c', b'r', ..]) => take()?,
            (b"ctl", [b'd', b'r', b'o', b'p', number @ ..]) => drop_one(number)?,
            _ => return Err(Error::Failed),
        }
        Ok(data.len())
    }
}
