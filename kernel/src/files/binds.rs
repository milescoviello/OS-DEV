use core::fmt::{self, Write};

use super::{Error, Path, Result};
use crate::bindings::{app_current, app_ns_id, app_set_ns_id};
use crate::lock::Lock;

const MOST_BINDS: usize = 8;
const MOST_NAMESPACES: usize = 8;
const LONGEST: usize = 63;

#[derive(Clone, Copy)]
struct Bind {
    from: Path,
    to: Path,
}

#[derive(Clone, Copy)]
struct Namespace {
    binds: [Option<Bind>; MOST_BINDS],
    is_used: bool,
}

static NAMESPACES: Lock<[Namespace; MOST_NAMESPACES]> =
    Lock::new([Namespace { binds: [None; MOST_BINDS], is_used: false }; MOST_NAMESPACES]);

fn own_index() -> usize {
    // SAFETY: only reads a number of the running program, or answers 0 without one.
    let index = unsafe { app_ns_id(app_current()) };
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
    // SAFETY: only looks up the running program.
    let program = unsafe { app_current() };
    if program.is_null() {
        return Err(Error::Failed);
    }
    let own = own_index();
    let mut namespaces = NAMESPACES.lock();
    let new = (1..MOST_NAMESPACES).find(|&index| !namespaces[index].is_used).ok_or(Error::Failed)?;
    namespaces[new] = Namespace { is_used: true, ..namespaces[own] };
    // SAFETY: the running program does not go away meanwhile.
    unsafe { app_set_ns_id(program, new as i32) };
    Ok(())
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let index = own_index();
    let binds = NAMESPACES.lock()[index].binds;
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
        assert!(apply(&binds, &[b'a'; 256]).is_err());
        assert!(apply(&binds, &[&b"/data/"[..], &[b'a'; 249]].concat()).is_err());
    }
}
