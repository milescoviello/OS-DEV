use core::ffi::c_int;
use core::fmt::{self, Write};

use super::kinds::Kind;
use super::{Open, all_open, count, get};
use crate::log;
use crate::processes::Process;

struct Printed<'a>(&'a Open);

impl fmt::Display for Printed<'_> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.0.kind.file().print(out)
    }
}

pub fn print_all(process: Process, out: &mut impl Write) -> fmt::Result {
    let mut is_empty = true;
    for (number, open) in all_open(process, |_| true) {
        writeln!(out, "{number}: {}", Printed(&open))?;
        is_empty = false;
    }
    if is_empty { writeln!(out, "(no open fds)") } else { Ok(()) }
}

pub fn numbers(process: Process) -> impl Iterator<Item = c_int> {
    all_open(process, |_| true).map(|(number, _)| number)
}

pub fn report(process: Process, why: &str) {
    log!("[fd] descriptors of pid {} ({why}):", process.id());
    for (number, open) in all_open(process, |_| true) {
        log!("[fd]   {number}: {}{}", Printed(&open), if open.waits() { "" } else { " (does not wait)" });
    }
}

pub fn count_streams(process: Process) -> usize {
    count(process, |open| matches!(&open.kind, Kind::Socket(socket) if socket.stream().is_some()))
}

pub fn report_one(number: c_int) {
    match Process::current().and_then(|process| get(process, number)) {
        Some(open) => log!("[fd]   {number}: {}", Printed(&open)),
        None => log!("[fd]   {number}: not open"),
    }
}
