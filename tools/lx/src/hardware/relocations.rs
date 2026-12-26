use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use crate::linux::{READ, WRITE, result};
use crate::memory::PAGE;
use crate::report::Report;

unsafe extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    fn mprotect(at: *mut c_void, len: usize, protection: c_int) -> c_int;
}

const COUNT: usize = 4096;
type Table = [extern "C" fn(); COUNT];

/// `ld.so` writes 4096 addresses into the table and then makes it read-only. A page fault that fills it anew would lose
/// them, and a program calls through zeros.
pub fn lxrelo(_: &[String]) -> i32 {
    const NOW: c_int = 2;
    let mut report = Report::new("LXRELO");
    let folder = std::env::current_exe().ok().and_then(|path| path.parent().map(|folder| folder.join("lxrelolib.so")));
    let path = CString::new(folder.expect("a folder").into_os_string().into_encoded_bytes()).expect("a path");
    // SAFETY: the library belongs to this probe, and its names have these types.
    let (table, target, calls) = unsafe {
        let library = dlopen(path.as_ptr(), NOW);
        assert!(!library.is_null(), "{path:?} is there");
        let table = dlsym(library, c"TABLE".as_ptr()).cast::<Table>();
        (table, dlsym(library, c"lx_target".as_ptr()), &*dlsym(library, c"CALLS".as_ptr()).cast::<AtomicUsize>())
    };
    let right = || {
        // SAFETY: the table stays loaded.
        let entries = unsafe { table.cast::<[usize; COUNT]>().read_volatile() };
        entries.iter().filter(|&&entry| entry == target.addr()).count()
    };
    report.check_eq(right(), COUNT, "every address of the table is relocated");
    // SAFETY: each entry is a function of the library.
    unsafe { *table }.iter().for_each(|call| call());
    report.check_eq(calls.load(Relaxed), COUNT, "...and can be called");
    let page = table.addr() & !(PAGE - 1);
    let set = |protection| {
        // SAFETY: only pages of the table change, which nothing else uses.
        result(unsafe { mprotect(page as *mut c_void, PAGE, protection) })
    };
    report.check_eq([set(READ), set(READ | WRITE)], [Ok(0); 2], "a page of it becomes writable again");
    // SAFETY: it is writable now.
    unsafe { table.cast::<usize>().write_volatile(target.addr()) };
    report.check_eq(right(), COUNT, "...and a write to it loses no address");
    report.check_eq(set(READ), Ok(0), "...before it is read-only as before");
    report.finish()
}
