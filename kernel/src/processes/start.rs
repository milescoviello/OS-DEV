use alloc::vec::Vec;
use core::ffi::{c_char, c_int};
use core::sync::atomic::{AtomicI32, Ordering::*};

use capi::export;
use capi::memory::text;

use super::exec::{first_registers, texts};
use super::load::{self, File, Loaded, copy};
use super::{Process, Stage, embedded, end, names, rights, threads, waiting_windows};
use crate::bindings::{app, virtio_gpu_has_3d};
use crate::files::{Path, directory};
use crate::lock::Lock;
use crate::{descriptors, log, measure};

const DISK: &[u8] = b"/disk2";

const VARIABLES: [&[u8]; 31] = [
    b"PATH=/bin:/usr/bin",
    b"HOME=/root",
    b"TERM=xterm-256color",
    b"LD_LIBRARY_PATH=/usr/lib64:/lib64:/usr/lib/gcc/x86_64-pc-linux-gnu/15:/usr/lib64/binutils/x86_64-pc-linux-gnu/2.46.0",
    b"XDG_RUNTIME_DIR=/run",
    b"WAYLAND_DISPLAY=wayland-0",
    b"GDK_BACKEND=wayland",
    b"MOZ_ENABLE_WAYLAND=1",
    b"MOZ_DISABLE_CONTENT_SANDBOX=1",
    b"MOZ_DISABLE_GMP_SANDBOX=1",
    b"MOZ_DISABLE_RDD_SANDBOX=1",
    b"MOZ_DISABLE_SOCKET_PROCESS=1",
    b"XDG_CONFIG_HOME=/root/.config",
    b"XDG_CACHE_HOME=/root/.cache",
    b"XDG_DATA_HOME=/root/.local/share",
    b"FONTCONFIG_PATH=/etc/fonts",
    b"LANG=C.UTF-8",
    b"MOZ_DISABLE_WAYLAND_PROXY=1",
    b"MOZ_X11_EGL=0",
    b"MOZ_DISABLE_GPU_PROCESS=1",
    b"MOZ_WEBRENDER_SOFTWARE=1",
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
const WITHOUT_GRAPHICS_CARD: [&[u8]; 2] = [b"LIBGL_ALWAYS_SOFTWARE=1", b"MOZ_ACCELERATED=0"];

struct Wishes {
    for_all: Vec<Vec<u8>>,
    for_next: Vec<Vec<u8>>,
    directory: Option<Path>,
}

/// What the kernel's command line adds for Linux programs.
static WISHES: Lock<Wishes> = Lock::new(Wishes { for_all: Vec::new(), for_next: Vec::new(), directory: None });
static LAST: AtomicI32 = AtomicI32::new(0);

#[derive(Clone, Copy, Default)]
struct Caller {
    shown_in: Option<Process>,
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
    process.0.parent.store(plan.caller.parent, Relaxed);
    process.0.shown_in.store(super::pointer(plan.caller.shown_in), Relaxed);
    process.0.entry.store(loaded.entry, Relaxed);
    descriptors::start(process, is_linux);
    if let Some((promises, path)) = plan.jail {
        rights::jail(process, promises, path)?;
    }
    if let Some(path) = plan.linux_directory {
        _ = directory::set_for(process, path);
        names(process).directory.set(path);
    }
    let start = first_registers(&loaded);
    loaded.memory.give_to(process);
    let task = threads::add_task(process, start)?;
    LAST.store(process.id(), Relaxed);
    process.live(task);
    Some(())
}

fn start(loaded: Loaded, measured: &[u8], plan: &Plan) -> Option<Process> {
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

fn start_embedded(name: &[u8], argument: &[u8], jail: Option<(u32, &[u8])>) -> Option<Process> {
    let Some(program) = embedded::find(name) else {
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

fn has_graphics_card() -> bool {
    unsafe extern "C" {
        static g_wl_drm_enable: AtomicI32;
    }
    // SAFETY: a switch from the kernel's command line, and a question that takes no arguments.
    unsafe { virtio_gpu_has_3d() != 0 && g_wl_drm_enable.load(Relaxed) != 0 }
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
    let graphics = if has_graphics_card() { WITH_GRAPHICS_CARD } else { WITHOUT_GRAPHICS_CARD };
    let wishes = for_all.iter().chain(&for_next).map(Vec::as_slice);
    let variables: Vec<&[u8]> = VARIABLES.into_iter().chain(graphics).chain(wishes).collect();

    let file = File::open(path)?;
    let loaded = load::linux(&file, &arguments, &variables)?;
    start(loaded, file.stored(), &Plan { caller, linux_directory: Some(directory), ..Plan::new(path, argument) })
}

pub fn linux(path: &[u8], arguments: &[&[u8]]) -> Option<Process> {
    start_linux(path, arguments, b"", Caller::default())
}

fn number(process: Option<Process>) -> c_int {
    process.map_or(-1, Process::id)
}

fn status(process: Option<Process>) -> c_int {
    if process.is_some() { 0 } else { -1 }
}

fn add_wish(text: &[u8], choose: impl FnOnce(&mut Wishes) -> &mut Vec<Vec<u8>>) {
    if let Some(copy) = copy(text) {
        choose(&mut WISHES.lock()).push(copy);
    }
}

export! {
    fn app_last_spawn_pid() -> c_int { LAST.load(Relaxed) }
}

export! {
    unsafe fn app_spawn_named(name: *const c_char) -> c_int { status(start_embedded(text(name), b"", None)) }
    unsafe fn app_spawn_named_arg(name: *const c_char, argument: *const c_char) -> c_int {
        let argument = if argument.is_null() { b"" } else { text(argument) };
        status(start_embedded(text(name), argument, None))
    }
    unsafe fn app_spawn_jailed(name: *const c_char, promises: u32, path: *const c_char) -> c_int {
        let path = if path.is_null() { b"" } else { text(path) };
        status(start_embedded(text(name), b"", Some((promises, path))))
    }
    unsafe fn app_spawn_from_file(path: *const c_char) -> c_int {
        let path = text(path);
        status(load::read_whole(path).and_then(|bytes| start_native(&bytes, &Plan::new(path, b""))))
    }
    unsafe fn app_spawn_linux_from_file(path: *const c_char) -> c_int {
        status(linux(text(path), &[]))
    }
    unsafe fn app_spawn_linux_from_file_arg(path: *const c_char, argument: *const c_char) -> c_int {
        status(start_linux(text(path), &[], text(argument), Caller::default()))
    }
    unsafe fn app_spawn_linux_from_file_argv(
        path: *const c_char, arguments: *const *const c_char, count: c_int,
    ) -> c_int {
        status(linux(text(path), &texts(arguments, count).unwrap_or_default()))
    }
    unsafe fn app_spawn_linux_for(
        program: *mut app, path: *const c_char, arguments: *const *const c_char, count: c_int,
    ) -> c_int {
        let shown_in = Process::of(program);
        let caller = Caller { shown_in, parent: shown_in.map_or(0, Process::id) };
        number(start_linux(text(path), &texts(arguments, count).unwrap_or_default(), b"", caller))
    }
    unsafe fn app_set_env(variable: *const c_char) { add_wish(text(variable), |wishes| &mut wishes.for_all) }
    unsafe fn app_set_next_env(variable: *const c_char) { add_wish(text(variable), |wishes| &mut wishes.for_next) }
    unsafe fn app_set_next_cwd(path: *const c_char) { WISHES.lock().directory = Path::new(&[text(path)]).ok(); }
}
