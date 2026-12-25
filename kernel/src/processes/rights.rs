use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_void};
use core::fmt::{self, Write};

use capi::export;
use capi::memory::text;

use super::{MOST, Process};
use crate::bindings::{app, app_t, bpf_ctx, bpf_insn, bpf_run_prog, bpf_verify};
use crate::files::Path;
use crate::lock::Lock;

const MOST_PATHS: usize = 8;
const LONGEST_FILTER: usize = 64;

const READ: u32 = 1 << 0;
const WRITE: u32 = 1 << 1;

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
    filter: Vec<bpf_insn>,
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

fn parse_promises(names: &[u8]) -> Option<u32> {
    let words = names.split(|byte| matches!(byte, b' ' | b'\t')).filter(|word| !word.is_empty());
    words.map(|word| PROMISES.iter().position(|name| *name == word)).try_fold(0, |all, place| Some(all | 1 << place?))
}

fn parse_access(letters: &[u8]) -> u32 {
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

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

fn of(program: *mut app_t) -> Option<Process> {
    Process::of(program.cast::<app>())
}

export! {
    fn app_is_pledged(program: *mut app_t) -> c_int {
        of(program).is_some_and(|process| rights(process).lock().promises.is_some()).into()
    }
    fn app_promises(program: *mut app_t) -> u32 {
        of(program).and_then(|process| rights(process).lock().promises).unwrap_or(0)
    }
    fn app_pledge(program: *mut app_t, promises: u32) -> c_int {
        status(of(program).and_then(|process| rights(process).lock().promise(promises)))
    }
    fn app_seccomp_filter_active(program: *mut app_t) -> c_int {
        of(program).is_some_and(|process| !rights(process).lock().filter.is_empty()).into()
    }
}

export! {
    unsafe fn rights_jail(program: *mut app, promises: u32, path: *const c_char) -> c_int {
        let Some(process) = Process::of(program) else { return -1 };
        let mut rights = rights(process).lock();
        let path = text(path);
        status(rights.promise(promises).and_then(|()| {
            if path.is_empty() { Some(()) } else { rights.unveil(path, READ | WRITE) }
        }))
    }
    unsafe fn app_pledge_parse(names: *const c_char, out: *mut u32) -> c_int {
        status(parse_promises(text(names)).map(|promises| out.write(promises)))
    }
    unsafe fn app_unveil_parse(letters: *const c_char) -> u32 {
        if letters.is_null() { 0 } else { parse_access(text(letters)) }
    }
    unsafe fn app_unveil(program: *mut app_t, path: *const c_char, access: u32) -> c_int {
        let path = if path.is_null() { &[] } else { text(path) };
        status(of(program).and_then(|process| rights(process).lock().unveil(path, access)))
    }
    unsafe fn app_unveil_ok(program: *mut app_t, path: *const c_char, writes: c_int) -> c_int {
        let access = if writes != 0 { WRITE } else { READ };
        of(program).is_none_or(|process| rights(process).lock().may_open(text(path), access)).into()
    }
    unsafe fn app_seccomp_filter_install(code: *const c_void, len: c_int) -> c_int {
        let Some(process) = Process::current() else { return -1 };
        let mut filter = Vec::new();
        let is_right = (1..=LONGEST_FILTER as c_int).contains(&len) && filter.try_reserve_exact(len as usize).is_ok();
        if !is_right || bpf_verify(code.cast(), len) != 0 {
            return -1;
        }
        filter.extend((0..len as usize).map(|at| code.cast::<bpf_insn>().add(at).read()));
        // The program can change its copy between the check and the use, so the kernel's copy is checked too.
        if bpf_verify(filter.as_ptr(), len) != 0 {
            return -1;
        }
        let before = core::mem::replace(&mut rights(process).lock().filter, filter);
        drop(before);
        0
    }
    unsafe fn app_seccomp_filter_check(program: *mut app_t, call: u64, a: u64, b: u64, c: u64) -> c_long {
        const ALLOWED: c_long = 1;
        let Some(process) = of(program) else { return ALLOWED };
        let context = bpf_ctx { dir: call as u32, proto: a as u32, sport: b as u32, dport: c as u32, len: 0 };
        let rights = rights(process).lock();
        bpf_run_prog(rights.filter.as_ptr(), rights.filter.len() as c_int, &raw const context)
    }
}
