use core::fmt::{self, Write};

use super::{Error, Path, Result};
use crate::lock::Lock;
use crate::processes::Process;

const MOST_BINDS: usize = 8;
const MOST_NAMESPACES: usize = 8;
const LONGEST: usize = 63;

#[derive(Clone)]
struct Bind {
    from: Path,
    to: Path,
}

#[derive(Clone)]
struct Namespace {
    binds: [Option<Bind>; MOST_BINDS],
}

static NAMESPACES: Lock<[Namespace; MOST_NAMESPACES]> =
    Lock::new([const { Namespace { binds: [const { None }; MOST_BINDS] } }; MOST_NAMESPACES]);

fn own_index() -> usize {
    let index = Process::current().map_or(0, Process::namespace);
    usize::try_from(index).ok().filter(|&index| index < MOST_NAMESPACES).unwrap_or(0)
}

fn rest_below<'a>(name: &'a [u8], directory: &[u8]) -> Option<&'a [u8]> {
    name.strip_prefix(directory).filter(|rest| rest.is_empty() || rest.starts_with(b"/"))
}

fn apply(binds: &[Option<Bind>], name: &[u8]) -> Result<Path> {
    let inside = binds.iter().flatten().filter_map(|bind| Some((bind, rest_below(name, bind.to.bytes())?)));
    match inside.min_by_key(|(_, rest)| rest.len()) {
        Some((bind, rest)) if name.starts_with(b"/") => Path::new(&[bind.from.bytes(), rest]),
        _ => Path::new(&[name]),
    }
}

pub fn resolve(name: &[u8]) -> Result<Path> {
    let index = own_index();
    apply(&NAMESPACES.lock()[index].binds, name)
}

pub fn add(from: &[u8], to: &[u8]) -> Result<()> {
    if ![from, to].iter().all(|path| path.starts_with(b"/") && path.len() <= LONGEST) {
        return Err(Error::Failed);
    }
    let bind = Bind { from: Path::new(&[from])?, to: Path::new(&[to])? };
    let index = own_index();
    let mut namespaces = NAMESPACES.lock();
    let place = namespaces[index].binds.iter_mut().find(|place| place.is_none()).ok_or(Error::Failed)?;
    *place = Some(bind);
    Ok(())
}

pub fn unshare() -> Result<()> {
    let process = Process::current().ok_or(Error::Failed)?;
    let own = own_index();
    let mut namespaces = NAMESPACES.lock();
    let is_used = |index: usize| Process::alive().any(|process| process.namespace() == index as i32);
    let new = (1..MOST_NAMESPACES).find(|&index| !is_used(index)).ok_or(Error::Failed)?;
    namespaces[new] = namespaces[own].clone();
    process.enter_namespace(new as i32);
    Ok(())
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let index = own_index();
    let binds = NAMESPACES.lock()[index].binds.clone();
    writeln!(out, "  TO                    FROM")?;
    for Bind { from, to } in binds.iter().flatten() {
        let padding = 22usize.saturating_sub(to.bytes().len());
        writeln!(out, "  {}{:padding$}{}", to.bytes().escape_ascii(), "", from.bytes().escape_ascii())?;
    }
    if binds.iter().all(Option::is_none) {
        writeln!(out, "  (none — `bind <from> <to>`)")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_bind_wins_and_only_whole_names_count() {
        let bind =
            |from: &[u8], to: &[u8]| Some(Bind { from: Path::new(&[from]).unwrap(), to: Path::new(&[to]).unwrap() });
        let binds = [bind(b"/disk2", b"/data"), None, bind(b"/tmp", b"/data/new")];
        for (name, expected) in [
            (&b"/data"[..], &b"/disk2"[..]),
            (b"/data/a", b"/disk2/a"),
            (b"/data/new/a", b"/tmp/a"),
            (b"/data/newer", b"/disk2/newer"),
            (b"/database", b"/database"),
            (b"data/a", b"data/a"),
        ] {
            assert_eq!(apply(&binds, name).unwrap().bytes(), expected);
        }
        let deep = b"/deep".repeat(Path::MOST / 5 + 1);
        assert!(apply(&binds, &deep).is_err());
        assert!(apply(&binds, &[&b"/data"[..], &deep[..Path::MOST - 6]].concat()).is_err());
        assert!(apply(&binds, &deep[..Path::MOST - 6]).is_ok());
        assert!(apply(&binds, &[b'a'; 255]).is_ok());
        assert!(apply(&binds, &[b'a'; 256]).is_err());
    }
}
