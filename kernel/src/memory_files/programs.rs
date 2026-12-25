use core::ffi::{c_char, c_int, c_ulong, c_void};
use core::sync::atomic::Ordering::Relaxed;

use capi::export;
use capi::memory::text;

use super::{File, LONGEST_NAME, PAGES_ADDED, end_all};
use crate::task;

const NO_SUCH_FILE: c_int = -2;
const ALREADY_THERE: c_int = -17;
const WRONG_NAME: c_int = -22;
const NO_ROOM: c_int = -28;
const NAME_TOO_LONG: c_int = -36;

pub fn open(name: &[u8], creates: bool, is_new: bool) -> Result<File, c_int> {
    if name.is_empty() {
        return Err(WRONG_NAME);
    }
    if name.len() > LONGEST_NAME {
        return Err(NAME_TOO_LONG);
    }
    match File::find(name) {
        Some(file) if creates && is_new => {
            file.release();
            Err(ALREADY_THERE)
        }
        Some(file) => Ok(file),
        None if creates => File::new_listed(name).ok_or(NO_ROOM),
        None => Err(NO_SUCH_FILE),
    }
}

fn on<T>(index: c_int, or: T, run: impl FnOnce(File) -> T) -> T {
    File::get(index).map_or(or, run)
}

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

/// # Safety
/// `name` is null or a C string.
unsafe fn name_of<'a>(name: *const c_char) -> &'a [u8] {
    // SAFETY: passed on to the caller.
    if name.is_null() { &[] } else { unsafe { text(name) } }
}

unsafe extern "C" fn end_files(_: *mut c_void) {
    const LOOK_AGAIN_MS: u64 = 200;
    loop {
        end_all();
        task::sleep_ms(LOOK_AGAIN_MS);
    }
}

export! {
    fn app_memfd_obj_ref(index: c_int) { on(index, (), File::share); }
    fn app_memfd_obj_unref(index: c_int) { on(index, (), File::release); }
    fn memory_files_grown() -> c_ulong { PAGES_ADDED.load(Relaxed) }
    fn memory_file_reserve(index: c_int, size: c_ulong) -> c_int { on(index, -1, |file| status(file.reserve(size))) }
    fn memory_file_frame(index: c_int, offset: c_ulong) -> u64 { on(index, 0, |file| file.frame_at(offset).unwrap_or(0)) }
    fn memory_files_start() {
        // SAFETY: the task takes no argument.
        unsafe { task::new::create(end_files, core::ptr::null_mut(), task::new::Plan::KERNEL) };
    }
}

export! {
    unsafe fn app_shm_unlink(name: *const c_char) -> c_int {
        match name_of(name) {
            [] => WRONG_NAME,
            name => if File::take_off_list(name).is_some() { 0 } else { NO_SUCH_FILE },
        }
    }
    unsafe fn app_memfd_obj_info(
        index: c_int, start: *mut *mut c_void, size: *mut c_ulong, room: *mut c_ulong,
    ) -> c_int {
        let Some(info) = File::get(index).map(File::info).filter(|info| info.room > 0) else { return -1 };
        if let Some(start) = start.as_mut() {
            *start = info.start.cast();
        }
        if let Some(size) = size.as_mut() {
            *size = info.size;
        }
        if let Some(room) = room.as_mut() {
            *room = info.room;
        }
        0
    }
}
