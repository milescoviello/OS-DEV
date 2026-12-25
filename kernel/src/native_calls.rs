mod arguments;
pub mod check;
mod descriptors;
mod files;
mod ipc;
mod machine;
mod memory;
mod network;
pub mod packed_files;
mod processes;
mod signals;
#[cfg(test)]
mod tests;
mod time;
mod window;

use core::fmt::{self, Write};

use crate::bindings::registers;
use crate::lock::with_interrupts;
use crate::memory::flush;
use crate::processes::rights::{self, Verdict};
use crate::processes::{Process, names, trace as tracing};
use crate::{bpf, log, signals as deliver, task, trace};

pub use arguments::{Answer, Arguments, Plain, read_plain, write_plain};

const MOST: usize = 400;

type Needs = u32;

#[derive(Clone, Copy)]
pub struct Call {
    number: usize,
    name: &'static str,
    needs: Needs,
    can_wait: bool,
    run: fn(&mut Arguments) -> u64,
}

macro_rules! calls {
    (@can_wait) => { false };
    (@can_wait waits) => { true };
    ($($number:ident $needs:ident $($can_wait:ident)? |$a:ident| => $run:expr;)*) => {
        pub const CALLS: &[super::Call] = &[$(super::Call {
            number: crate::bindings::$number as usize,
            name: super::without_prefix(stringify!($number)),
            needs: crate::processes::rights::$needs,
            can_wait: super::calls!(@can_wait $($can_wait)?),
            run: |$a| super::answer(|| Some($run)),
        }),*];
    };
}
use calls;

const fn without_prefix(name: &'static str) -> &'static str {
    const PREFIX: usize = "SYS_".len();
    name.split_at(PREFIX).1
}

fn answer<T: Answer>(run: impl FnOnce() -> Option<T>) -> u64 {
    run().word()
}

static TABLE: [Option<Call>; MOST] = {
    let groups = [
        descriptors::CALLS,
        files::CALLS,
        ipc::CALLS,
        machine::CALLS,
        memory::CALLS,
        network::CALLS,
        packed_files::CALLS,
        processes::CALLS,
        signals::CALLS,
        time::CALLS,
        window::CALLS,
    ];
    let mut table = [None; MOST];
    let mut group = 0;
    while group < groups.len() {
        let mut at = 0;
        while at < groups[group].len() {
            let call = groups[group][at];
            assert!(table[call.number].is_none(), "two system calls have the same number");
            table[call.number] = Some(call);
            at += 1;
        }
        group += 1;
    }
    table
};

fn find(number: u64) -> Option<&'static Call> {
    TABLE.get(usize::try_from(number).ok()?)?.as_ref()
}

fn name(number: u64) -> &'static str {
    find(number).map_or("?", |call| call.name)
}

fn run(call: &Call, arguments: &mut Arguments) -> u64 {
    if call.can_wait { with_interrupts(|| (call.run)(arguments)) } else { (call.run)(arguments) }
}

fn end_for(process: Process, why: &str, number: u64) -> ! {
    const REFUSED: i32 = -1;
    let title = names(process).title.get();
    log!(
        "[{why}] pid {} ({}) made system call {number} ({}) -- ending it",
        process.id(),
        title.escape_ascii(),
        name(number)
    );
    process.exit(REFUSED)
}

fn answer_of_others(process: Process, number: u64, [a, b, c]: [u64; 3]) -> Option<u64> {
    let needs = find(number).map_or(rights::NOTHING, |call| call.needs);
    if !rights::has_promised(process, needs) {
        end_for(process, "pledge", number);
    }
    if let Some(result) = tracing::ask_about(process, [number, a, b, c]) {
        return Some(result.cast_unsigned());
    }
    match rights::filter(process, [number, a, b, c]) {
        Verdict::Allowed => None,
        Verdict::Refused => Some(u64::MAX),
        Verdict::Ends => end_for(process, "seccomp", number),
    }
}

fn dispatch(registers: &mut registers) {
    flush::pay();
    let process = Process::current();
    let (number, first_three) = (registers.rax, [registers.rdi, registers.rsi, registers.rdx]);
    let is_logged = process.is_some_and(tracing::is_logged);
    bpf::trace_call(number, first_three);

    let result = process.and_then(|process| answer_of_others(process, number, first_three)).unwrap_or_else(|| {
        let Some(call) = find(number) else {
            log!("[kernel] unknown syscall {number}");
            return u64::MAX;
        };
        run(call, &mut Arguments::new(registers, process))
    });
    registers.rax = result;
    if let Some(process) = process.filter(|_| is_logged) {
        let [a, b, c] = first_three;
        log!("[strace {}] {}({a:#x}, {b:#x}, {c:#x}) = {result:#x}", process.id(), name(number));
        trace::add(task::id(), name(number).as_bytes(), first_three, result);
    }
    deliver::deliver_pending(registers);
}

pub fn handle(registers: &mut registers) {
    task::enter_kernel();
    dispatch(registers);
    task::leave_kernel();
}

pub fn print_counts(out: &mut impl Write) -> fmt::Result {
    let mut is_empty = true;
    for (number, count) in bpf::counts().filter(|(_, count)| *count > 0) {
        writeln!(out, "{:<18}{count}", name(number as u64))?;
        is_empty = false;
    }
    if is_empty { writeln!(out, "(no syscall trace loaded -- run `syscount` to start counting)") } else { Ok(()) }
}
