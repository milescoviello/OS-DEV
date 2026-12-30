use alloc::format;
use alloc::vec::Vec;

use disk::ext2::WayOut;

use super::{Error, FileSystem, Path, Result, binds, directory};
use crate::processes::{Process, names};

pub const ROOT: &[u8] = b"/disk2";
const MOST_LINKS: usize = 40;

/// A program that changed its root still sees what the kernel makes, as if someone had mounted it there.
pub fn own_root() -> Path {
    let root = Process::current().map(|process| names(process).root.get()).filter(|root| !root.is_empty());
    root.or_else(|| Path::new(&[ROOT]).ok()).unwrap_or(Path::EMPTY)
}

pub fn is_made_by_the_kernel(name: &[u8]) -> bool {
    let below = |directory: &[u8]| name.strip_prefix(directory).is_some_and(|rest| rest.is_empty() || rest[0] == b'/');
    [&b"/proc"[..], b"/dev", b"/sys"].into_iter().any(below)
}

pub fn has_dots(path: &[u8]) -> bool {
    path.split(|&byte| byte == b'/').any(|name| matches!(name, b"." | b".."))
}

pub fn as_seen_from<'a>(root: &[u8], path: &'a [u8]) -> &'a [u8] {
    match path.strip_prefix(root) {
        Some(b"") => b"/",
        Some(rest) if rest.starts_with(b"/") => rest,
        _ => path,
    }
}

/// What the kernel makes has no entries for `.` and `..`, and it is not on the disk where a relative path leads.
pub fn into_what_the_kernel_makes(path: Path) -> Result<Path> {
    let seen = as_seen_from(ROOT, path.bytes());
    if !has_dots(seen) {
        return if is_made_by_the_kernel(seen) { Path::new(&[seen]) } else { Ok(path) };
    }
    let mut parts: Vec<&[u8]> = Vec::new();
    for name in seen.split(|&byte| byte == b'/').filter(|name| !name.is_empty() && *name != b".") {
        if name == b".." {
            parts.truncate(parts.len().saturating_sub(2));
        } else {
            parts.try_reserve(2).map_err(|_| Error::Failed)?;
            parts.extend([b"/", name]);
        }
    }
    let settled = Path::new(&parts)?;
    match (is_made_by_the_kernel(settled.bytes()), is_made_by_the_kernel(seen)) {
        (true, _) => Ok(settled),
        (false, true) => Path::new(&[&own_root(), settled.bytes()]),
        (false, false) => Ok(path),
    }
}

fn with_slash(path: &[u8]) -> &[u8] {
    &path[..path.iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash + 1)]
}

pub fn behind(link: &[u8], target: &[u8], rest: &[u8]) -> Result<Path> {
    let whole = match target {
        [b'/', ..] if is_made_by_the_kernel(target) => Path::new(&[target, rest])?,
        [b'/', ..] => Path::new(&[&own_root(), target, rest])?,
        _ => Path::new(&[with_slash(link), target, rest])?,
    };
    into_what_the_kernel_makes(whole)
}

fn above(volume: &[u8], rest: &[u8]) -> Result<Path> {
    let outside =
        with_slash(volume).strip_suffix(b"/").filter(|outside| !outside.is_empty() && volume != own_root().bytes());
    Path::new(&[outside.unwrap_or(volume), rest])
}

fn beyond(way: &WayOut, seen: &[u8], system: &dyn FileSystem, path: &Path) -> Result<Path> {
    let (inside, rest) = path.split_at(way.end);
    let volume = format!("/disk{}/", system.mount_with_inodes().ok_or(Error::Failed)? + 1);
    let whole = Path::new(&[volume.as_bytes(), inside])?;
    let before = seen.strip_suffix(rest).filter(|before| before.starts_with(b"/")).unwrap_or(&whole);
    match &way.target {
        Some(target) => behind(before, target, rest),
        None => {
            let volume = before.strip_suffix(inside).unwrap_or(volume.as_bytes());
            above(volume.strip_suffix(b"/").unwrap_or(volume), rest)
        }
    }
}

pub(super) fn follow<T>(
    name: &[u8],
    mut run: impl FnMut(&Path, &'static dyn FileSystem, &Path) -> Result<T>,
) -> Result<T> {
    let mut later = None;
    for _ in 0..=MOST_LINKS {
        let seen = later.as_ref().map_or(name, Path::bytes);
        let real = binds::resolve(seen)?;
        let (system, path) = directory::find(&real)?;
        match run(&real, system, &path) {
            Err(Error::LeadsAway) => {
                if let Some(way) = system.way_out(&path)? {
                    later = Some(beyond(&way, seen, system, &path)?);
                }
            }
            result => return result,
        }
    }
    Err(Error::TooManyLinks)
}

pub fn settled(name: &[u8], follows_last: bool) -> Result<Path> {
    let mut seen = Path::new(&[name])?;
    for _ in 0..=MOST_LINKS {
        let (system, path) = directory::find(&binds::resolve(&seen)?)?;
        let way = system.way_out(&path).ok().flatten();
        let Some(way) = way.filter(|way| follows_last || way.target.is_none() || way.end < path.len()) else {
            return Ok(seen);
        };
        seen = beyond(&way, &seen, system, &path)?;
    }
    Err(Error::TooManyLinks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_leads_to_where_linux_programs_see_it() {
        for (link, target, rest, found) in [
            ("/disk2/a/link", "b", "/c", "/disk2/a/b/c"),
            ("/disk2/link", "/etc", "/x", "/disk2/etc/x"),
            ("/disk2/link", "/dev/shm/x", "/y", "/dev/shm/x/y"),
            ("/disk2/etc/mtab", "../proc/self/mounts", "", "/proc/self/mounts"),
            ("/disk2/etc/link", "../../../device", "", "/disk2/etc/../../../device"),
            ("/dev/shm/link", "../null", "", "/dev/null"),
            ("/dev/shm/link", "../../usr", "/bin", "/disk2/usr/bin"),
        ] {
            let path = behind(link.as_bytes(), target.as_bytes(), rest.as_bytes()).unwrap();
            assert_eq!(path.bytes(), found.as_bytes(), "{link} -> {target}");
        }
    }

    #[test]
    fn only_a_mounted_volume_has_something_above_it() {
        for (volume, found) in [
            ("/disk2/mnt/stick", "/disk2/mnt/x"),
            ("/dev/shm", "/dev/x"),
            ("/disk2", "/disk2/x"),
            ("/disk3", "/disk3/x"),
        ] {
            assert_eq!(above(volume.as_bytes(), b"/x").unwrap().bytes(), found.as_bytes());
        }
    }
}
