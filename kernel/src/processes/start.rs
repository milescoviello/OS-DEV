use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicI32, Ordering::*};

use super::embedded::find;
use super::exec::first_registers;
use super::identity::Identity;
use super::load::{self, File, Loaded, copy};
use super::names::ROOM_FOR_ARGUMENT;
use super::{Process, Stage, end, names, rights, threads, waiting_windows};
use crate::files::{Path, directory};
use crate::lock::Lock;
use crate::{descriptors, log, measure, render_node};

const DISK: &[u8] = b"/disk2";

const VARIABLES: [&[u8]; 29] = [
    b"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
    b"HOME=/root",
    b"TERM=xterm-256color",
    b"LD_LIBRARY_PATH=/usr/lib64:/lib64:/usr/lib/gcc/x86_64-pc-linux-gnu/15:/usr/lib64/binutils/x86_64-pc-linux-gnu/2.46.0",
    b"XDG_RUNTIME_DIR=/run",
    b"XDG_SESSION_TYPE=wayland",
    b"WAYLAND_DISPLAY=wayland-0",
    b"GDK_BACKEND=wayland",
    b"EGL_PLATFORM=wayland",
    b"MOZ_ENABLE_WAYLAND=1",
    b"MOZ_DISABLE_SOCKET_PROCESS=1",
    b"XDG_CONFIG_HOME=/root/.config",
    b"XDG_CACHE_HOME=/root/.cache",
    b"XDG_DATA_HOME=/root/.local/share",
    b"FONTCONFIG_PATH=/etc/fonts",
    b"LANG=C.UTF-8",
    b"MOZ_DISABLE_WAYLAND_PROXY=1",
    b"MOZ_X11_EGL=0",
    b"MOZ_DISABLE_GPU_PROCESS=1",
    b"CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
    b"NO_AT_BRIDGE=1",
    b"GTK_A11Y=none",
    b"GTK_USE_PORTAL=0",
    b"DBUS_SESSION_BUS_ADDRESS=unix:path=/run/dbus-absent",
    b"MOZ_DISABLE_A11Y=1",
    b"GSETTINGS_BACKEND=memory",
    b"GIO_USE_VFS=local",
    b"GVFS_DISABLE_FUSE=1",
    b"TMPDIR=/tmp",
];
const WITH_GRAPHICS_CARD: [&[u8]; 2] = [b"LIBGL_ALWAYS_SOFTWARE=0", b"MOZ_ACCELERATED=1"];
const WITHOUT_GRAPHICS_CARD: [&[u8]; 2] = [b"LIBGL_ALWAYS_SOFTWARE=1", b"MOZ_WEBRENDER=0"];

struct Wishes {
    for_all: Vec<Vec<u8>>,
    for_next: Vec<Vec<u8>>,
    directory: Option<Path>,
}

static WISHES: Lock<Wishes> = Lock::new(Wishes { for_all: Vec::new(), for_next: Vec::new(), directory: None });
static LAST: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, Default)]
struct Caller {
    shown_in: Option<Process>,
    has_own_window: bool,
    parent: c_int,
}

struct Plan<'a> {
    title: &'a [u8],
    argument: &'a [u8],
    caller: Caller,
    jail: Option<(u32, &'a [u8])>,
    linux_directory: Option<&'a [u8]>,
}

impl<'a> Plan<'a> {
    fn new(title: &'a [u8], argument: &'a [u8]) -> Self {
        Self { title, argument, caller: Caller::default(), jail: None, linux_directory: None }
    }
}

fn set_up(process: Process, loaded: Loaded, plan: &Plan) -> Option<()> {
    let is_linux = plan.linux_directory.is_some();
    process.start_anew();
    names(process).change(plan.title, plan.title, plan.argument);
    process.0.is_linux.store(is_linux, Relaxed);
    process.0.runs_program_of_parent.store(false, Relaxed);
    process.0.has_filters.store(false, Relaxed);
    process.0.parent.store(plan.caller.parent, Relaxed);
    let shown_in = if plan.caller.has_own_window { Some(process) } else { plan.caller.shown_in };
    process.0.shown_in.store(super::pointer(shown_in), Relaxed);
    process.0.entry.store(loaded.entry, Relaxed);
    process.0.first_stack.store(loaded.stack, Relaxed);
    descriptors::start(process, is_linux);
    if let Some((promises, path)) = plan.jail {
        rights::jail(process, promises, path)?;
    }
    if let Some(path) = plan.linux_directory {
        _ = directory::set_for(process, path);
        names(process).directory.set(Path::new(&[path]).ok()?);
    }
    let start = first_registers(&loaded);
    process.start_heap(loaded.heap_start);
    loaded.memory.give_to(process);
    let task = threads::add_task(process, start)?;
    LAST.store(process.id(), Relaxed);
    process.live(task);
    Some(())
}

fn start(loaded: Loaded, measured: &[u8], plan: &Plan) -> Option<Process> {
    if plan.argument.len() >= ROOM_FOR_ARGUMENT {
        log!("[app] '{}' does not start: its argument is too long", plan.title.escape_ascii());
        return None;
    }
    let process = Process::claim()?;
    measure::extend(measure::PROGRAMS, measured, plan.title);
    if set_up(process, loaded, plan).is_none() {
        end::release(process);
        process.set_stage(Stage::Free);
        return None;
    }
    waiting_windows::add(process);
    Some(process)
}

fn start_native(bytes: &[u8], plan: &Plan) -> Option<Process> {
    start(load::native(bytes)?, load::stored(bytes), plan)
}

pub fn embedded(name: &[u8], argument: &[u8], jail: Option<(u32, &[u8])>) -> Option<Process> {
    let Some(program) = find(name) else {
        log!("[app] no such program: '{}'", name.escape_ascii());
        return None;
    };
    let process = start_native(program.image(), &Plan { jail, ..Plan::new(program.title(), argument) });
    if process.is_none() {
        log!("[app] '{}' failed to launch (no free slot, or out of memory loading it)", name.escape_ascii());
    }
    process
}

fn is_on_disk(path: &[u8]) -> bool {
    path.strip_prefix(DISK).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
}

/// Programs take the first variable with a name, so a wish has to replace the usual one.
fn with_wishes<'a>(
    usual: impl Iterator<Item = &'a [u8]>,
    wishes: impl Iterator<Item = &'a Vec<u8>> + Clone,
) -> Vec<&'a [u8]> {
    fn name(variable: &[u8]) -> Option<&[u8]> {
        variable.split(|&byte| byte == b'=').next()
    }
    let is_kept = |variable: &&[u8]| !wishes.clone().any(|wish| name(wish) == name(variable));
    usual.filter(is_kept).chain(wishes.clone().map(Vec::as_slice)).collect()
}

fn start_linux(path: &[u8], arguments: &[&[u8]], argument: &[u8], caller: Caller) -> Option<Process> {
    let (for_all, for_next, wanted) = {
        let mut wishes = WISHES.lock();
        let for_all = wishes.for_all.clone();
        (for_all, core::mem::take(&mut wishes.for_next), wishes.directory.take())
    };
    let own = Process::current().map(|process| names(process).directory.get());
    let directory = match (&wanted, &own) {
        (Some(wanted), _) => wanted.bytes(),
        (None, Some(own)) => own,
        (None, None) => DISK,
    };
    let directory = if is_on_disk(directory) { directory } else { DISK };

    let name = path.strip_prefix(DISK).filter(|rest| rest.starts_with(b"/")).unwrap_or(path);
    let only = [argument];
    let rest = if arguments.is_empty() && !argument.is_empty() { &only } else { arguments };
    let arguments: Vec<&[u8]> = [name].into_iter().chain(rest.iter().copied()).collect();
    let graphics = if render_node::buffer_layout().is_some() { WITH_GRAPHICS_CARD } else { WITHOUT_GRAPHICS_CARD };
    let variables = with_wishes(VARIABLES.into_iter().chain(graphics), for_all.iter().chain(&for_next));

    let file = File::open(path)?;
    let loaded = load::linux(&file, &Identity::ROOT, &arguments, &variables)?;
    start(loaded, file.stored(), &Plan { caller, linux_directory: Some(directory), ..Plan::new(path, argument) })
}

pub fn from_file(path: &[u8]) -> Option<()> {
    start_native(&load::read_whole(path)?, &Plan::new(path, b"")).map(|_| ())
}

pub fn linux_for(path: &[u8], arguments: &[&[u8]], starter: Process) -> Option<Process> {
    start_linux(path, arguments, b"", Caller { shown_in: Some(starter), parent: starter.id(), ..Caller::default() })
}

pub fn linux(path: &[u8], arguments: &[&[u8]]) -> Option<Process> {
    start_linux(path, arguments, b"", Caller::default())
}

pub fn linux_in_own_window(path: &[u8], arguments: &[&[u8]]) -> Option<Process> {
    start_linux(path, arguments, b"", Caller { has_own_window: true, ..Caller::default() })
}

fn add_wish(text: &[u8], choose: impl FnOnce(&mut Wishes) -> &mut Vec<Vec<u8>>) {
    if let Some(copy) = copy(text) {
        choose(&mut WISHES.lock()).push(copy);
    }
}

pub fn set_for_all(variable: &[u8]) {
    add_wish(variable, |wishes| &mut wishes.for_all);
}

pub fn set_for_next(variable: &[u8]) {
    add_wish(variable, |wishes| &mut wishes.for_next);
}

pub fn start_next_in(directory: &[u8]) {
    WISHES.lock().directory = Path::new(&[directory]).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wish_replaces_the_usual_variable() {
        let wishes = [&b"A=3"[..], b"C=4"].map(<[u8]>::to_vec);
        let variables = with_wishes([&b"A=1"[..], b"AB=2"].into_iter(), wishes.iter());
        assert_eq!(variables, [&b"AB=2"[..], b"A=3", b"C=4"]);
    }
}
