mod object;

use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::Write;

use capi::export;
use capi::memory::slice;

use crate::bindings::vfs_read;
use crate::executable::Area;
use crate::lock::Lock;
use crate::text::print_to;
use crate::{log, symbols};

const ROOM: usize = 65536;
const MODULES: usize = 8;
const NAME: usize = 31;
const TEST_MODULE: &CStr = c"TESTMOD.KO";

type Function = unsafe extern "C" fn() -> c_int;

#[unsafe(link_section = ".jitexec")]
static CODE: Area<ROOM> = Area::new();

struct Module {
    name: [u8; NAME],
    size: usize,
    end: Option<Function>,
}

/// The room is given back only when no module is left, because modules lie one behind the other.
struct Modules {
    all: [Option<Module>; MODULES],
    used: usize,
}

static LOADED: Lock<Modules> = Lock::new(Modules { all: [const { None }; MODULES], used: 0 });

fn name_of(module: &Module) -> &[u8] {
    module.name.split(|&byte| byte == 0).next().unwrap_or_default()
}

/// # Safety
/// `at` is the start of a function in a loaded module.
unsafe fn function(at: usize) -> Function {
    // SAFETY: passed on to the caller, and the area is executable.
    unsafe { core::mem::transmute::<*mut u8, Function>(CODE.start().add(at)) }
}

fn install(image: &[u8], name: &[u8]) -> Option<Function> {
    let mut modules = LOADED.lock();
    let slot = modules.all.iter().position(Option::is_none)?;
    let place = modules.used.next_multiple_of(16);
    let base = CODE.start().addr() as u64 + place as u64;
    let loaded = object::load(image, base, ROOM.checked_sub(place)?, symbols::address_of);
    let loaded = loaded.inspect_err(|error| log!("[module] {} is refused: {error:?}", name.escape_ascii())).ok()?;
    let start = place + loaded.start?;
    // SAFETY: the room behind the last module is not in use, and the loader found both functions in this module.
    let (start, end) = unsafe {
        CODE.write(place, &loaded.bytes)?;
        (function(start), loaded.end.map(|end| function(place + end)))
    };
    let mut module = Module { name: [0; NAME], size: loaded.bytes.len(), end };
    module.name.iter_mut().zip(name).for_each(|(slot, &byte)| *slot = byte);
    modules.used = place + module.size;
    modules.all[slot] = Some(module);
    Some(start)
}

fn load(image: &[u8], name: &[u8]) -> c_long {
    // SAFETY: a module's start function takes nothing. Whoever may load modules may run code in the kernel.
    install(image, name).map_or(-1, |start| unsafe { start() }.into())
}

fn unload(name: &[u8]) -> Option<()> {
    let mut modules = LOADED.lock();
    let module =
        modules.all.iter_mut().find(|slot| slot.as_ref().is_some_and(|module| name_of(module) == name))?.take()?;
    if let Some(end) = module.end {
        // SAFETY: as in `load`, and the module's room stays as it is until this lock is free.
        unsafe { end() };
    }
    if modules.all.iter().all(Option::is_none) {
        modules.used = 0;
    }
    Some(())
}

fn load_from_disk(path: &CStr, name: &[u8]) -> c_long {
    let mut image = Vec::new();
    if image.try_reserve_exact(ROOM).is_err() {
        return -1;
    }
    image.resize(ROOM, 0);
    // SAFETY: the path is a C string, and the buffer has the size passed with it.
    let len = unsafe { vfs_read(path.as_ptr(), image.as_mut_ptr().cast(), ROOM as c_ulong) };
    usize::try_from(len).map_or(-1, |len| load(&image[..len.min(ROOM)], name))
}

fn test() {
    let result = load_from_disk(TEST_MODULE, b"testmod");
    let is_unloaded = unload(b"testmod").is_some();
    let mark = if result == 42 && is_unloaded { "ok" } else { "!!" };
    log!("[ {mark} ] modules: the test module returned {result} (want 42) and was unloaded: {is_unloaded}");
}

export! {
    fn module_selftest() { test() }
    fn module_load_builtin() -> c_long { load_from_disk(TEST_MODULE, b"testmod") }
}

export! {
    unsafe fn module_load_named(image: *const c_void, len: c_ulong, name: *const c_char) -> c_long {
        load(slice(image.cast(), len as usize), CStr::from_ptr(name).to_bytes())
    }
    unsafe fn module_unload(name: *const c_char) -> c_int {
        if unload(CStr::from_ptr(name).to_bytes()).is_some() { 0 } else { -1 }
    }
    unsafe fn module_list(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| {
            let modules = LOADED.lock();
            modules.all.iter().flatten().try_for_each(|module| {
                writeln!(out, "{} {}", name_of(module).escape_ascii(), module.size)
            })
        })
    }
}
