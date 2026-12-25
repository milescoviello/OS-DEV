use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::{MOST, Process};
use crate::bpf;
use crate::bpf::Instruction;
use crate::bpf::Packet;
use crate::files::Path;
use crate::lock::Lock;

const MOST_PATHS: usize = 8;
const LONGEST_FILTER: usize = 64;

pub const READ: u32 = 1 << 0;
pub const WRITE: u32 = 1 << 1;

pub const NOTHING: u32 = 0;
pub const STDIO: u32 = 1 << 0;
pub const RPATH: u32 = 1 << 1;
pub const WPATH: u32 = 1 << 2;
pub const INET: u32 = 1 << 3;
pub const GFX: u32 = 1 << 4;
pub const PROC: u32 = 1 << 5;
pub const VM: u32 = 1 << 6;
pub const POWER: u32 = 1 << 7;
pub const THREAD: u32 = 1 << 8;

const PROMISES: [&[u8]; 9] = [b"stdio", b"rpath", b"wpath", b"inet", b"gfx", b"proc", b"vm", b"power", b"thread"];

#[derive(Clone, Copy)]
struct Visible {
    path: Path,
    access: u32,
}

/// What a native program gave up. Nothing here can be taken back, and children inherit it.
struct Rights {
    promises: Option<u32>,
    visible: Option<Vec<Visible>>,
    is_final: bool,
    filter: Vec<Instruction>,
}

static RIGHTS: [Lock<Rights>; MOST] = [const { Lock::new(Rights::ALL) }; MOST];

impl Rights {
    const ALL: Self = Self { promises: None, visible: None, is_final: false, filter: Vec::new() };

    fn copy(&self) -> Option<Self> {
        fn copy<T: Clone>(items: &[T]) -> Option<Vec<T>> {
            let mut copy = Vec::new();
            copy.try_reserve_exact(items.len()).ok()?;
            copy.extend_from_slice(items);
            Some(copy)
        }
        let visible = match &self.visible {
            Some(visible) => Some(copy(visible)?),
            None => None,
        };
        Some(Self { promises: self.promises, visible, is_final: self.is_final, filter: copy(&self.filter)? })
    }

    fn promise(&mut self, promises: u32) -> Option<()> {
        self.promises.is_none_or(|before| promises & !before == 0).then_some(())?;
        self.promises = Some(promises);
        Some(())
    }

    fn unveil(&mut self, path: &[u8], access: u32) -> Option<()> {
        let visible = self.visible.get_or_insert_default();
        if path.is_empty() {
            self.is_final = true;
            return Some(());
        }
        let has_room = !self.is_final && visible.len() < MOST_PATHS && visible.try_reserve(1).is_ok();
        has_room.then_some(())?;
        visible.push(Visible { path: Path::new(&[path]).ok()?, access });
        Some(())
    }

    fn may_open(&self, path: &[u8], access: u32) -> bool {
        self.visible.as_ref().is_none_or(|visible| visible.iter().any(|entry| entry.covers(path, access)))
    }
}

impl Visible {
    /// The file systems do not tell upper and lower case apart either.
    fn covers(&self, path: &[u8], access: u32) -> bool {
        let own = self.path.bytes();
        let is_inside = path.len() >= own.len()
            && path[..own.len()].eq_ignore_ascii_case(own)
            && path.get(own.len()).is_none_or(|&next| next == b'/');
        is_inside && self.access & access != 0
    }
}

pub fn parse_promises(names: &[u8]) -> Option<u32> {
    let words = names.split(|byte| matches!(byte, b' ' | b'\t')).filter(|word| !word.is_empty());
    words.map(|word| PROMISES.iter().position(|name| *name == word)).try_fold(0, |all, place| Some(all | 1 << place?))
}

pub fn parse_access(letters: &[u8]) -> u32 {
    letters.iter().fold(0, |all, letter| match letter.to_ascii_lowercase() {
        b'r' => all | READ,
        b'w' | b'c' => all | WRITE,
        _ => all,
    })
}

fn rights(process: Process) -> &'static Lock<Rights> {
    &RIGHTS[process.slot()]
}

fn replace(process: Process, new: Rights) {
    let before = core::mem::replace(&mut *rights(process).lock(), new);
    drop(before);
}

pub fn start(process: Process) {
    replace(process, Rights::ALL);
}

pub fn jail(process: Process, promises: u32, path: &[u8]) -> Option<()> {
    let mut rights = rights(process).lock();
    rights.promise(promises)?;
    if path.is_empty() { Some(()) } else { rights.unveil(path, READ | WRITE) }
}

pub fn fork(child: Process, parent: Process) -> Option<()> {
    let copy = rights(parent).lock().copy()?;
    replace(child, copy);
    Some(())
}

pub fn print(process: Process, out: &mut impl Write) -> fmt::Result {
    let promises = match rights(process).lock().promises {
        None => return out.write_str("(unrestricted)"),
        Some(0) => return out.write_str("(none)"),
        Some(promises) => promises,
    };
    let names = PROMISES.iter().enumerate().filter(|(place, _)| promises & 1 << place != 0);
    for (count, (_, name)) in names.enumerate() {
        write!(out, "{}{}", if count > 0 { " " } else { "" }, name.escape_ascii())?;
    }
    Ok(())
}

pub fn has_promised(process: Process, needs: u32) -> bool {
    needs == NOTHING || rights(process).lock().promises.is_none_or(|promises| promises & needs != 0)
}

pub fn promise(process: Process, promises: u32) -> Option<()> {
    rights(process).lock().promise(promises)
}

pub fn unveil(process: Process, path: &[u8], access: u32) -> Option<()> {
    rights(process).lock().unveil(path, access)
}

pub fn may_open(process: Process, path: &[u8], access: u32) -> bool {
    rights(process).lock().may_open(path, access)
}

pub enum Verdict {
    Allowed,
    Refused,
    Ends,
}

pub fn filter(process: Process, [call, a, b, c]: [u64; 4]) -> Verdict {
    const REFUSED: i64 = 0;
    const ENDS: i64 = 2;
    let context = Packet { dir: call as u32, proto: a as u32, sport: b as u32, dport: c as u32, len: 0 };
    let rights = rights(process).lock();
    match if rights.filter.is_empty() { None } else { Some(bpf::run(&rights.filter, &context)) } {
        Some(REFUSED) => Verdict::Refused,
        Some(ENDS) => Verdict::Ends,
        _ => Verdict::Allowed,
    }
}

/// The kernel's copy is what is checked, because the program can change its own at any time.
pub fn install_filter(process: Process, code: &[u8]) -> Option<()> {
    let filter = bpf::copy(code).filter(|filter| (1..=LONGEST_FILTER).contains(&filter.len()))?;
    bpf::is_valid(&filter).then_some(())?;
    let before = core::mem::replace(&mut rights(process).lock().filter, filter);
    drop(before);
    Some(())
}
