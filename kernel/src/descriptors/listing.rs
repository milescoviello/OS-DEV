use alloc::sync::Arc;
use core::ffi::{CStr, c_char, c_int};
use core::fmt::{self, Write};

use capi::export;

use super::kinds::Kind;
use super::{Open, all_open, count, get};
use crate::bindings::{app, app_t};
use crate::log;
use crate::processes::Process;
use crate::text::print_to;

struct Printed<'a>(&'a Open);

impl fmt::Display for Printed<'_> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.0.kind.file().print(out)
    }
}

fn print_all(process: Process, out: &mut impl Write) -> fmt::Result {
    let mut is_empty = true;
    for (number, open) in all_open(process, |_| true) {
        writeln!(out, "{number}: {}", Printed(&open))?;
        is_empty = false;
    }
    if is_empty { writeln!(out, "(no open fds)") } else { Ok(()) }
}

fn report(process: Process, why: &str) {
    log!("[fd] descriptors of pid {} ({why}):", process.id());
    for (number, open) in all_open(process, |_| true) {
        log!("[fd]   {number}: {}{}", Printed(&open), if open.waits() { "" } else { " (does not wait)" });
    }
}

export! {
    fn descriptors_streams(program: *mut app) -> c_int {
        let is_stream = |open: &Arc<Open>| matches!(&open.kind, Kind::Socket(socket) if socket.stream().is_some());
        Process::of(program).map_or(0, |process| count(process, is_stream)) as c_int
    }
    fn descriptors_report_one(number: c_int) {
        match Process::current().and_then(|process| get(process, number)) {
            Some(open) => log!("[fd]   {number}: {}", Printed(&open)),
            None => log!("[fd]   {number}: not open"),
        }
    }
}

export! {
    unsafe fn app_format_fds(program: *mut app_t, out: *mut c_char, size: c_int) -> c_int {
        let Some(process) = Process::of(program.cast()) else { return 0 };
        print_to(out, size, |out| print_all(process, out))
    }
    unsafe fn descriptors_report(id: c_int, why: *const c_char) {
        if let Some(process) = Process::find_or_current(id) {
            report(process, CStr::from_ptr(why).to_str().unwrap_or_default());
        }
    }
}
