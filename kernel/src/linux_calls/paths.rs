use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::Arguments;
use super::errors::{EBADF, ELOOP, ENAMETOOLONG, ENOENT, ENOMEM, ENOTDIR, Errno};
use super::permissions::check_way;
use crate::descriptors::programs::{is_directory, is_only_a_place, path_of, sort};
use crate::files::{self, Path};
use crate::log;
use crate::processes::{Process, names};

const ROOT: &[u8] = b"/disk2";
pub const FROM_CURRENT_DIRECTORY: i32 = -100;

/// A program that changed its root still sees what the kernel makes, as if someone had mounted it there.
fn own_root() -> Path {
    let root = Process::current().map(|process| names(process).root.get()).filter(|root| !root.is_empty());
    root.or_else(|| Path::new(&[ROOT]).ok()).unwrap_or(Path::EMPTY)
}

fn has_own_root() -> bool {
    Process::current().is_some_and(|process| !names(process).root.get().is_empty())
}

fn join(parts: &[&[u8]]) -> Result<Path, Errno> {
    const REPORTS: u32 = 8;
    const SHOWN: usize = 80;
    static TOO_LONG: AtomicU32 = AtomicU32::new(0);
    Path::new(parts).map_err(|_| {
        if TOO_LONG.fetch_add(1, Relaxed) < REPORTS {
            let name = parts.last().copied().unwrap_or_default();
            let start = &name[..name.len().min(SHOWN)];
            log!("[linux] a path is too long: \"{}...\", {} bytes", start.escape_ascii(), name.len());
        }
        ENAMETOOLONG
    })
}

fn without_slashes(path: &[u8]) -> Result<Path, Errno> {
    let end = path.iter().rposition(|&byte| byte != b'/').map_or(1, |last| last + 1);
    join(&[&path[..end.min(path.len())]])
}

pub fn in_own_proc(id: i32, name: &[u8]) -> Option<&[u8]> {
    match name {
        b"/dev/stdin" => return Some(b"fd/0"),
        b"/dev/stdout" => return Some(b"fd/1"),
        b"/dev/stderr" => return Some(b"fd/2"),
        _ => {}
    }
    if let Some(name) = name.strip_prefix(b"/dev/").filter(|name| name.starts_with(b"fd/")) {
        return Some(name);
    }
    let name = name.strip_prefix(b"/proc/")?;
    if let Some(rest) = name.strip_prefix(b"self/") {
        return Some(rest);
    }
    let (number, rest) = split_number(name)?;
    (number == id).then(|| rest.strip_prefix(b"/"))?
}

pub fn in_proc(name: &[u8]) -> Option<(Process, &[u8])> {
    let (id, rest) = split_number(name.strip_prefix(b"/proc/")?)?;
    Some((Process::find(id)?, rest.strip_prefix(b"/")?))
}

fn split_number(text: &[u8]) -> Option<(i32, &[u8])> {
    let end = text.iter().position(|byte| !byte.is_ascii_digit()).unwrap_or(text.len());
    Some((str::from_utf8(&text[..end]).ok()?.parse().ok()?, &text[end..]))
}

pub fn own_descriptor(id: i32, name: &[u8]) -> Option<(i32, &[u8])> {
    split_number(in_own_proc(id, name)?.strip_prefix(b"fd/")?)
}

pub fn is_made_by_the_kernel(name: &[u8]) -> bool {
    let below = |directory: &[u8]| name.strip_prefix(directory).is_some_and(|rest| rest.is_empty() || rest[0] == b'/');
    [&b"/proc"[..], b"/dev", b"/sys"].into_iter().any(below)
}

fn without_dots(mut name: &[u8]) -> &[u8] {
    while let Some(rest) = name.strip_prefix(b"./") {
        name = rest;
    }
    name
}

fn has_dots(path: &[u8]) -> bool {
    path.split(|&byte| byte == b'/').any(|name| matches!(name, b"." | b".."))
}

/// What the kernel makes has no entries for `.` and `..`, and it is not on the disk where a relative path leads.
fn into_what_the_kernel_makes(path: Path) -> Result<Path, Errno> {
    let seen = as_seen(path.bytes());
    if !has_dots(seen) {
        return if is_made_by_the_kernel(seen) { join(&[seen]) } else { Ok(path) };
    }
    let mut parts: Vec<&[u8]> = Vec::new();
    for name in seen.split(|&byte| byte == b'/').filter(|name| !name.is_empty() && *name != b".") {
        if name == b".." {
            parts.truncate(parts.len().saturating_sub(2));
        } else {
            parts.try_reserve(2).map_err(|_| ENOMEM)?;
            parts.extend([b"/", name]);
        }
    }
    let settled = join(&parts)?;
    match (is_made_by_the_kernel(settled.bytes()), is_made_by_the_kernel(seen)) {
        (true, _) => Ok(settled),
        (false, true) => join(&[&own_root(), settled.bytes()]),
        (false, false) => Ok(path),
    }
}

fn target_of_link(link: &[u8]) -> Option<Path> {
    let mut target = Vec::new();
    target.try_reserve_exact(Path::MOST).ok()?;
    target.resize(Path::MOST, 0);
    let len = files::read_link(link, &mut target).ok()?;
    let target = target.get(..len)?;
    if target.starts_with(b"/") {
        return join(&[&own_root(), target]).ok();
    }
    let slash = link.iter().rposition(|&byte| byte == b'/')?;
    join(&[&link[..=slash], target]).ok()
}

/// What is open keeps this name. With a `..` in it, it would lead nowhere once the directory before that is removed,
/// as when `rm -r` goes back up from a deep directory.
pub fn without_ups(path: Path) -> Result<Path, Errno> {
    resolve(path, false, &|_| Ok(()))
}

/// The file systems follow a last link by themselves, but from the root of the volume.
pub fn as_followed(path: Path) -> Result<Path, Errno> {
    if has_own_root() && !is_made_by_the_kernel(path.bytes()) { without_links(path) } else { Ok(path) }
}

pub fn path_of_open(a: &Arguments) -> Result<Path, Errno> {
    path_of(a.int(0)).filter(|_| !is_only_a_place(a.int(0))).ok_or(EBADF)
}

pub fn without_links(path: Path) -> Result<Path, Errno> {
    resolve(path, true, &|_| Ok(()))
}

pub fn resolve(path: Path, follows_all: bool, may_pass: &dyn Fn(&[u8]) -> Result<(), Errno>) -> Result<Path, Errno> {
    const MOST_LINKS: usize = 40;
    let (mut path, mut links, root) = (path, 0, own_root());
    'again: loop {
        if !follows_all && !has_dots(path.bytes()) {
            return Ok(path);
        }
        let mut done: Vec<u8> = Vec::new();
        done.try_reserve_exact(path.bytes().len() + 1).map_err(|_| ENOMEM)?;
        let mut rest = path.bytes();
        while let Some(name) = rest.split(|&byte| byte == b'/').next().filter(|_| !rest.is_empty()) {
            rest = rest.get(name.len() + 1..).unwrap_or_default();
            let goes_up = name == b"..";
            if matches!(name, b"" | b".") {
                continue;
            }
            if !done.is_empty() {
                may_pass(&done)?;
            }
            if !goes_up {
                done.push(b'/');
                done.extend_from_slice(name);
            }
            let target = if goes_up || follows_all { target_of_link(&done) } else { None };
            if let Some(target) = target {
                links += 1;
                if links > MOST_LINKS {
                    return Err(ELOOP);
                }
                path = join(&[target.bytes(), if goes_up { b"/../" } else { b"/" }, rest])?;
                continue 'again;
            }
            if !goes_up {
                continue;
            }
            let (status, _) = files::status(&done, false).map_err(|_| ENOENT)?;
            status.is_directory().then_some(()).ok_or(ENOTDIR)?;
            if done != root.bytes() {
                done.truncate(done.iter().rposition(|&byte| byte == b'/').unwrap_or(0));
            }
        }
        return join(&[&done]);
    }
}

pub fn translate(process: Process, name: &[u8]) -> Result<Path, Errno> {
    let path = into_what_the_kernel_makes(translate_as_written(process, name)?)?;
    check_way(process, &path)?;
    Ok(path)
}

pub fn refuse_slash_behind_file(name: &[u8], path: Path) -> Result<Path, Errno> {
    let is_file = || files::status(path.bytes(), true).is_ok_and(|(status, _)| !status.is_directory());
    if name.ends_with(b"/") && is_file() { Err(ENOTDIR) } else { Ok(path) }
}

/// Linux programs see the second disk as their root.
fn translate_as_written(process: Process, name: &[u8]) -> Result<Path, Errno> {
    let slashes = name.iter().take_while(|&&byte| byte == b'/').count();
    let name = &name[slashes.saturating_sub(1)..];
    if name.starts_with(b"/") {
        let inside_open = own_descriptor(process.id(), name).filter(|(_, rest)| rest.starts_with(b"/"));
        if let Some((directory, rest)) = inside_open.and_then(|(number, rest)| Some((path_of(number)?, rest))) {
            let directory = directory.bytes();
            return join(&[directory.strip_suffix(b"/").unwrap_or(directory), rest]);
        }
        let own = in_own_proc(process.id(), name).map(|file| (process, file));
        if let Some((process, b"exe")) = own.or_else(|| in_proc(name)) {
            return join(&[&names(process).path.get()]);
        }
        if name == b"/dev/fd/" {
            return join(&[b"/proc/self/fd"]);
        }
        if is_made_by_the_kernel(name) {
            return join(&[name]);
        }
        return without_slashes(join(&[&own_root(), name])?.bytes());
    }
    let directory = names(process).directory.get();
    let directory = if directory.is_empty() { ROOT } else { &directory };
    let slash: &[u8] = if directory.ends_with(b"/") { b"" } else { b"/" };
    without_slashes(join(&[directory, slash, without_dots(name)])?.bytes())
}

pub fn translate_at(process: Process, directory: i32, name: &[u8]) -> Result<Path, Errno> {
    if name.starts_with(b"/") || directory == FROM_CURRENT_DIRECTORY {
        return translate(process, name);
    }
    match path_of(directory) {
        Some(_) if !name.is_empty() && !is_directory(directory) => Err(ENOTDIR),
        Some(directory) => {
            let slash: &[u8] = if directory.bytes().ends_with(b"/") { b"" } else { b"/" };
            let path = join(&[directory.bytes(), slash, without_dots(name)])?;
            let path = into_what_the_kernel_makes(without_slashes(path.bytes())?)?;
            check_way(process, &path)?;
            Ok(path)
        }
        None if sort(directory).is_some() => Err(ENOTDIR),
        None => Err(EBADF),
    }
}

/// `/proc/self/fd/5` is a link to what is open there, and tools change a file through it when they have no name for it.
pub fn behind_descriptor(path: Path) -> Path {
    let number = Process::current().and_then(|process| own_descriptor(process.id(), as_seen(path.bytes())));
    number.filter(|(_, rest)| rest.is_empty()).and_then(|(number, _)| path_of(number)).unwrap_or(path)
}

pub fn as_seen(path: &[u8]) -> &[u8] {
    as_seen_from(ROOT, path)
}

pub fn as_seen_by_caller(path: &Path) -> Vec<u8> {
    as_seen_from(&own_root(), path.bytes()).to_vec()
}

fn as_seen_from<'a>(root: &[u8], path: &'a [u8]) -> &'a [u8] {
    match path.strip_prefix(root) {
        Some(b"") => b"/",
        Some(rest) if rest.starts_with(b"/") => rest,
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::tests::{end, start};

    #[test]
    fn names_lead_to_the_second_disk() {
        let process = start(71);
        names(process).directory.set(Path::new(&[b"/disk2/home"]).unwrap());
        for (name, path) in [
            ("/", "/disk2"),
            ("/usr/lib/", "/disk2/usr/lib"),
            ("/proc/self/maps", "/proc/self/maps"),
            ("/dev/null", "/dev/null"),
            ("/device", "/disk2/device"),
            ("././a", "/disk2/home/a"),
            ("", "/disk2/home"),
        ] {
            assert_eq!(translate(process, name.as_bytes()).unwrap().bytes(), path.as_bytes(), "{name}");
            assert_eq!(translate_at(process, -100, name.as_bytes()).unwrap().bytes(), path.as_bytes(), "{name}");
        }
        for (directory, name, path) in [
            ("/proc", ".", "/proc"),
            ("/proc", "", "/proc"),
            ("/proc", "..", "/disk2"),
            ("/proc", "./self/../uptime", "/proc/uptime"),
            ("/proc", "../etc", "/disk2/etc"),
            ("/disk2", "proc/uptime", "/proc/uptime"),
            ("/disk2", "dev", "/dev"),
            ("/disk2/etc", "../proc", "/proc"),
            ("/disk2/etc", "../home", "/disk2/etc/../home"),
            ("/disk2/etc", "proc", "/disk2/etc/proc"),
            ("/disk2/etc", "/proc/../../usr", "/disk2/usr"),
        ] {
            names(process).directory.set(Path::new(&[directory.as_bytes()]).unwrap());
            assert_eq!(translate(process, name.as_bytes()).unwrap().bytes(), path.as_bytes(), "{directory} {name}");
        }
        names(process).directory.set(Path::new(&[b"/disk2/home"]).unwrap());
        let deep = b"deep/".repeat(Path::MOST / 5);
        assert_eq!(translate(process, &deep[..4074]).unwrap().len(), 4074 + "/disk2/home/".len());
        assert_eq!(translate(process, &deep).err(), Some(ENAMETOOLONG));
        assert_eq!(translate(process, &[b'a'; 256]).err(), Some(ENAMETOOLONG));
        end(process);
    }

    #[test]
    fn a_program_finds_itself_in_proc() {
        assert_eq!(in_own_proc(7, b"/proc/self/exe"), Some(&b"exe"[..]));
        assert_eq!(in_own_proc(7, b"/proc/7/exe"), Some(&b"exe"[..]));
        assert_eq!(in_own_proc(7, b"/proc/8/exe"), None);
        assert_eq!(in_own_proc(7, b"/proc/7"), None);
        assert_eq!(own_descriptor(7, b"/proc/self/fd/12"), Some((12, &b""[..])));
        assert_eq!(own_descriptor(7, b"/proc/self/fd/12/a"), Some((12, &b"/a"[..])));
        assert_eq!(own_descriptor(7, b"/proc/self/fd/a"), None);
    }

    #[test]
    fn programs_see_their_own_root() {
        assert_eq!(as_seen(b"/disk2"), b"/");
        assert_eq!(as_seen(b"/disk2/usr"), b"/usr");
        assert_eq!(as_seen(b"/disk20"), b"/disk20");
        assert_eq!(as_seen(b"/proc/self"), b"/proc/self");
    }
}
