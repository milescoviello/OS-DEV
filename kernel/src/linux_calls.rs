mod addresses;
mod alsa;
mod arguments;
mod attributes;
pub mod backtrace;
mod camera;
mod clock_rate;
mod controls;
mod descriptors;
mod entry;
pub mod errors;
pub mod execute;
mod files;
pub mod filters;
mod futexes;
mod identities;
mod interfaces;
mod local_sockets;
mod loops;
mod memory;
mod messages;
mod mounts;
mod names;
mod owners;
pub mod paths;
mod permissions;
mod priorities;
pub mod processes;
pub mod record;
mod restart;
mod select;
mod side_data;
mod signals;
mod sockets;
mod sound;
mod splice;
mod status;
mod system;
mod system_v;
mod terminals;
mod time;
mod timers;
mod tracing;
mod usb;
pub mod waiting;

pub use system::host_name;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::cpu::{Registers, time_stamp};
use crate::lock::with_interrupts;
use crate::memory::flush;
use crate::native_calls::Answer;
use crate::processes::{Process, count_linux_call, tracees};
use crate::task::Interrupted;
use crate::{guests, log, signals as deliver, task};
use arguments::Arguments;
pub use entry::{set_up_this_cpu, use_stack};
use errors::{EINTR, ENOSYS, Errno, START_AGAIN};
use filters::Verdict;
pub use names::name;
pub use paths::as_seen;

const MOST: usize = 512;
const RETURN_FROM_HANDLER: usize = 15;

#[derive(Clone, Copy)]
pub struct Call {
    number: usize,
    #[cfg(test)]
    name: &'static str,
    can_wait: bool,
    run: fn(&mut Arguments) -> u64,
}

macro_rules! calls {
    (@can_wait) => { false };
    (@can_wait waits) => { true };
    ($($name:ident $number:literal $($can_wait:ident)? |$a:ident| => $run:expr;)*) => {
        pub const CALLS: &[super::Call] = &[$(super::Call {
            number: $number,
            #[cfg(test)]
            name: stringify!($name),
            can_wait: super::calls!(@can_wait $($can_wait)?),
            run: |$a| super::answer(|| Ok($run)),
        }),*];
    };
}
use calls;

fn answer<T: Answer>(run: impl FnOnce() -> Result<T, Errno>) -> u64 {
    run().map_or_else(Errno::word, Answer::word)
}

static TABLE: [Option<Call>; MOST] = {
    let groups = [
        controls::CALLS,
        descriptors::CALLS,
        execute::CALLS,
        files::CALLS,
        filters::CALLS,
        futexes::CALLS,
        identities::CALLS,
        memory::CALLS,
        messages::CALLS,
        mounts::CALLS,
        owners::CALLS,
        attributes::CALLS,
        priorities::CALLS,
        processes::CALLS,
        restart::CALLS,
        select::CALLS,
        signals::CALLS,
        sockets::CALLS,
        splice::CALLS,
        system::CALLS,
        system_v::CALLS,
        terminals::CALLS,
        time::CALLS,
        clock_rate::CALLS,
        timers::CALLS,
        tracing::CALLS,
        waiting::CALLS,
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

fn path_argument(number: usize) -> Option<usize> {
    match number {
        2 | 4 | 6 | 21 | 59 | 80 | 83 | 84 | 87 | 89 | 90 | 166 => Some(0),
        257 | 258 | 262 | 263 | 267 | 269 | 332 => Some(1),
        _ => None,
    }
}

fn report_missing(number: usize) {
    static REPORTED: [AtomicU64; MOST / 64] = [const { AtomicU64::new(0) }; MOST / 64];
    let bit = 1 << (number % 64);
    if REPORTED.get(number / 64).is_some_and(|reported| reported.fetch_or(bit, Relaxed) & bit == 0) {
        log!("[linux] a program made call {number} ({}), which does not exist here", name(number));
    }
}

/// Those that wait for a time do not, because they would wait for all of it again.
fn can_start_again(number: usize, registers: &Registers) -> bool {
    const FUTEX: usize = 202;
    match number {
        0..=2 | 16 | 19 | 20 | 42..=47 | 61 | 72 | 73 | 247 | 257 | 288 | 299 | 307 | 318 => true,
        FUTEX => registers.r10 == 0,
        _ => false,
    }
}

/// A program that runs a guest is told of every interruption, also of one that it asked for without a signal.
fn runs_guest(number: usize, registers: &Registers) -> bool {
    const IOCTL: usize = 16;
    number == IOCTL && u64::from(registers.rsi as u32) == guests::RUN
}

fn run(registers: &mut Registers) -> u64 {
    let number = registers.rax as usize;
    let Some(call) = TABLE.get(number).and_then(Option::as_ref) else {
        report_missing(number);
        return ENOSYS.word();
    };
    let arguments = &mut Arguments::new(registers);
    if call.can_wait { with_interrupts(|| (call.run)(arguments)) } else { (call.run)(arguments) }
}

fn dispatch(registers: &mut Registers, start: u64) {
    let Some(process) = Process::current() else { return };
    flush::pay();
    let is_made = !tracees::is_traced() || tracees::before_call(registers);
    let call = registers.rax as usize;
    if is_made {
        deliver::no_handler_yet();
        match filters::judge(process, registers) {
            Verdict::Runs => make_call(process, registers, start),
            Verdict::Answers(answer) => registers.rax = answer,
            Verdict::IsOver => return deliver::deliver_after_call(registers, None),
        }
    }
    let has_own_result = is_made && call != RETURN_FROM_HANDLER && !runs_guest(call, registers);
    let is_interrupted = has_own_result && [EINTR, START_AGAIN].map(Errno::word).contains(&registers.rax);
    let goes_on_after_handler = registers.rax == START_AGAIN.word() || can_start_again(call, registers);
    if tracees::is_traced() {
        tracees::after_call(registers);
    }
    deliver::deliver_after_call(registers, is_interrupted.then_some(Interrupted { call, goes_on_after_handler }));
}

fn make_call(process: Process, registers: &mut Registers, start: u64) {
    let number = registers.rax as usize;
    count_linux_call(process, number);
    let order = record::start(process, registers);
    registers.rax = run(registers);
    record::end(order, number, registers.rax, time_stamp().saturating_sub(start));
}

extern "C" fn handle(registers: &mut Registers) {
    let start = task::enter_kernel();
    dispatch(registers, start);
    task::leave_kernel();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_have_linuxs_numbers() {
        TABLE.iter().flatten().for_each(|call| assert_eq!(call.name, name(call.number)));
        assert_eq!([334, 424, 469, 9999].map(name), ["rseq", "pidfd_send_signal", "file_setattr", "?"]);
    }

    #[test]
    fn failures_are_negative_numbers() {
        assert_eq!(answer(|| Err::<(), _>(ENOSYS)).cast_signed(), -38);
        assert_eq!(answer(|| Ok(-1i32)).cast_signed(), -1);
        assert_eq!(answer(|| Ok(())), 0);
    }
}
