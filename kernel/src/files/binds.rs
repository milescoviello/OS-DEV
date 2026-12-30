use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::{Error, Path, Result};
use crate::lock::Lock;
use crate::processes::Process;

const MOST_BINDS: usize = 32;
const MOST_NAMESPACES: usize = 8;
const LONGEST: usize = 63;

#[derive(Clone)]
struct Bind {
    from: Path,
    to: Path,
    mounted: Option<Facts>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Rules {
    pub is_read_only: bool,
    pub ignores_set_ids: bool,
    pub has_no_devices: bool,
    pub runs_nothing: bool,
}

#[derive(Clone)]
struct Facts {
    source: Path,
    kind: &'static str,
    rules: Rules,
}

impl Bind {
    fn rules(&self) -> Rules {
        self.mounted.as_ref().map_or(Rules::default(), |facts| facts.rules)
    }
}

pub struct Mounted {
    pub from: Path,
    pub to: Path,
    pub source: Path,
    pub kind: &'static str,
    pub rules: Rules,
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
    let bind = Bind { from: Path::new(&[from])?, to: Path::new(&[to])?, mounted: None };
    insert(bind)
}

fn insert(bind: Bind) -> Result<()> {
    let index = own_index();
    let mut namespaces = NAMESPACES.lock();
    let place = namespaces[index].binds.iter_mut().find(|place| place.is_none()).ok_or(Error::Failed)?;
    *place = Some(bind);
    Ok(())
}

/// What is there goes away with the bind that it is replaced by, as only one can be seen.
pub fn mount(Mounted { from, to, source, kind, rules }: Mounted) -> Result<()> {
    _ = unmount(to.bytes());
    insert(Bind { from, to, mounted: Some(Facts { source, kind, rules }) })
}

fn on_mounted<T>(to: &[u8], run: impl FnOnce(&mut Option<Bind>) -> T) -> Result<T> {
    let index = own_index();
    let mut namespaces = NAMESPACES.lock();
    let is_it =
        |place: &&mut Option<Bind>| place.as_ref().is_some_and(|bind| bind.mounted.is_some() && bind.to.bytes() == to);
    namespaces[index].binds.iter_mut().find(is_it).map(run).ok_or(Error::Failed)
}

pub fn unmount(to: &[u8]) -> Result<()> {
    let before = on_mounted(to, Option::take)?;
    drop(before);
    Ok(())
}

pub fn source_of(to: &[u8]) -> Result<Path> {
    on_mounted(to, |place| place.as_ref().map(|bind| bind.from.clone()))?.ok_or(Error::Failed)
}

fn is_used(namespace: usize) -> bool {
    namespace == 0 || Process::alive().any(|process| process.namespace() == namespace as i32)
}

pub fn leads_to(directory: &[u8]) -> bool {
    let used: [bool; MOST_NAMESPACES] = core::array::from_fn(is_used);
    let namespaces = NAMESPACES.lock();
    let mut binds = namespaces.iter().zip(used).filter(|(_, is_used)| *is_used).flat_map(|(own, _)| &own.binds);
    binds.any(|bind| bind.as_ref().is_some_and(|bind| rest_below(bind.from.bytes(), directory).is_some()))
}

pub fn set_rules(to: &[u8], rules: Rules) -> Result<()> {
    on_mounted(to, |place| {
        if let Some(Bind { mounted: Some(facts), .. }) = place {
            facts.rules = rules;
        }
    })
}

pub fn have_rules() -> bool {
    let index = own_index();
    let namespaces = NAMESPACES.lock();
    namespaces[index].binds.iter().flatten().any(|bind| bind.rules() != Rules::default())
}

pub fn rules_of(name: &[u8]) -> Rules {
    let index = own_index();
    let namespaces = NAMESPACES.lock();
    let inside =
        namespaces[index].binds.iter().flatten().filter_map(|bind| Some((bind, rest_below(name, bind.to.bytes())?)));
    let nearest = inside.min_by_key(|(_, rest)| rest.len());
    nearest.map_or(Rules::default(), |(bind, _)| bind.rules())
}

pub fn mounted() -> Vec<Mounted> {
    let index = own_index();
    let binds = NAMESPACES.lock()[index].binds.clone();
    let shown = |Bind { from, to, mounted }| {
        let Facts { source, kind, rules } = mounted?;
        Some(Mounted { from, to, source, kind, rules })
    };
    binds.into_iter().flatten().filter_map(shown).collect()
}

pub fn unshare() -> Result<()> {
    let process = Process::current().ok_or(Error::Failed)?;
    let own = own_index();
    let mut namespaces = NAMESPACES.lock();
    let new = (1..MOST_NAMESPACES).find(|&index| !is_used(index)).ok_or(Error::Failed)?;
    namespaces[new] = namespaces[own].clone();
    process.enter_namespace(new as i32);
    Ok(())
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let index = own_index();
    let binds = NAMESPACES.lock()[index].binds.clone();
    writeln!(out, "  TO                    FROM")?;
    for Bind { from, to, .. } in binds.iter().flatten() {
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
        let bind = |from: &[u8], to: &[u8]| {
            Some(Bind { from: Path::new(&[from]).unwrap(), to: Path::new(&[to]).unwrap(), mounted: None })
        };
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
