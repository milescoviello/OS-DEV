use core::ffi::{CStr, c_char, c_int};
use core::fmt::{self, Write};

use capi::export;

use crate::ipc::inotify_feed;
use crate::lock::Lock;
use crate::text::{Text, print_to};

const CALLS: usize = 128;
const CALL_NAME: usize = 24;
const CHANGES: usize = 64;
const PATH: usize = 71;

#[derive(Clone, Copy)]
struct Call {
    program: c_int,
    name: [u8; CALL_NAME],
    arguments: [u64; 3],
    result: u64,
}

#[derive(Clone, Copy)]
struct Change {
    operation: u8,
    path: [u8; PATH],
}

/// The newest entries. An older one makes room for each new one.
struct Recent<T, const SIZE: usize> {
    entries: [T; SIZE],
    count: usize,
}

static CALLS_MADE: Lock<Recent<Call, CALLS>> = Lock::new(Recent {
    entries: [Call { program: 0, name: [0; CALL_NAME], arguments: [0; 3], result: 0 }; CALLS],
    count: 0,
});
static FILES_CHANGED: Lock<Recent<Change, CHANGES>> =
    Lock::new(Recent { entries: [Change { operation: 0, path: [0; PATH] }; CHANGES], count: 0 });

impl<T: Copy, const SIZE: usize> Recent<T, SIZE> {
    fn add(&mut self, entry: T) {
        self.entries[self.count % SIZE] = entry;
        self.count += 1;
    }

    fn oldest_first(&self) -> impl Iterator<Item = &T> {
        (self.count.saturating_sub(SIZE)..self.count).map(|at| &self.entries[at % SIZE])
    }
}

struct Cut<const SIZE: usize>([u8; SIZE]);

fn cut<const SIZE: usize>(text: &[u8]) -> [u8; SIZE] {
    let mut cut = [0; SIZE];
    cut.iter_mut().zip(text).for_each(|(slot, &byte)| *slot = byte);
    cut
}

impl<const SIZE: usize> fmt::Display for Cut<SIZE> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        let text = self.0.split(|&byte| byte == 0).next().unwrap_or_default();
        text.utf8_chunks().try_for_each(|part| out.write_str(part.valid()))
    }
}

/// Zero or less asks for the calls of every program.
fn print_calls(program: c_int, out: &mut Text) -> fmt::Result {
    let calls = CALLS_MADE.lock();
    let mut wanted = calls.oldest_first().filter(|call| program <= 0 || call.program == program).peekable();
    if wanted.peek().is_none() {
        writeln!(out, "  (no traced syscalls — write 'trace' to /proc/<pid>/ctl first)")?;
    }
    for call in wanted {
        let [a, b, c] = call.arguments;
        write!(out, "  ")?;
        if program <= 0 {
            write!(out, "[{}] ", call.program)?;
        }
        writeln!(out, "{}({a:#x}, {b:#x}, {c:#x}) = {:#x}", Cut(call.name), call.result)?;
    }
    Ok(())
}

fn print_changes(out: &mut Text) -> fmt::Result {
    let changes = FILES_CHANGED.lock();
    if changes.count == 0 {
        writeln!(out, "(no filesystem events yet)")?;
    }
    for Change { operation, path } in changes.oldest_first() {
        let operation = match operation {
            b'w' => "write  ",
            b'd' => "delete ",
            b'm' => "mkdir  ",
            b'r' => "rename ",
            b'l' => "symlink",
            _ => "?      ",
        };
        writeln!(out, "{operation} {}", Cut(*path))?;
    }
    Ok(())
}

export! {
    unsafe fn strace_record(program: c_int, name: *const c_char, a: u64, b: u64, c: u64, result: u64) {
        let name = cut(CStr::from_ptr(name).to_bytes());
        CALLS_MADE.lock().add(Call { program, name, arguments: [a, b, c], result });
    }
    unsafe fn strace_format(program: c_int, out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| print_calls(program, out))
    }
    unsafe fn fsevents_record(operation: c_char, path: *const c_char) {
        if !path.is_null() {
            let change = Change { operation: operation.cast_unsigned(), path: cut(CStr::from_ptr(path).to_bytes()) };
            FILES_CHANGED.lock().add(change);
            inotify_feed(operation, path);
        }
    }
    unsafe fn fsevents_format(out: *mut c_char, room: c_int) -> c_int { print_to(out, room, print_changes) }
}
