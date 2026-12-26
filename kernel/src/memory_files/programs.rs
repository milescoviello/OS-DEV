use core::ffi::{c_int, c_void};

use super::{File, LONGEST_NAME, end_all};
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

/// The C library gives a new semaphore its name this way, and then takes the first one away.
pub fn add_name(name: &[u8], new: &[u8]) -> c_int {
    const TOO_MANY_LINKS: c_int = -31;
    if new.is_empty() || new.len() > LONGEST_NAME {
        return NAME_TOO_LONG;
    }
    if let Some(file) = File::find(new) {
        file.release();
        return ALREADY_THERE;
    }
    match File::find(name) {
        None => NO_SUCH_FILE,
        Some(file) => {
            file.release();
            if File::add_name(name, new) { 0 } else { TOO_MANY_LINKS }
        }
    }
}

unsafe extern "C" fn end_files(_: *mut c_void) {
    const LOOK_AGAIN_MS: u64 = 200;
    loop {
        end_all();
        task::sleep_ms(LOOK_AGAIN_MS);
    }
}

pub fn remove(name: &[u8]) -> c_int {
    match name {
        [] => WRONG_NAME,
        name if File::take_off_list(name).is_some() => 0,
        _ => NO_SUCH_FILE,
    }
}

pub fn start() {
    // SAFETY: the task takes no argument.
    unsafe { task::new::create(end_files, core::ptr::null_mut(), task::new::Plan::KERNEL) };
}
