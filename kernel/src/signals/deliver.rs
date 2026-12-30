use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, Ordering::*};

use super::settings::change_mask;
use super::{
    DEFAULT, NEVER_BLOCKED, Outcome, Sent, Signal, action_of, linux, own_task, pending, pending_of, send, with,
};
use crate::cpu::Registers;
use crate::cpu::is_from_ring_3;
use crate::mappings;
use crate::memory::heap;
use crate::processes::tracees::{self, details_of};
use crate::processes::{Process, end_if_killed};
use crate::task::{Interrupted, Task};
use crate::{log, task, user};

const RED_ZONE: u64 = 128;
const WANTS_DETAILS: u32 = 1 << 2;
pub const USES_OTHER_STACK: u32 = 1 << 27;
const BAD_ACCESS: Signal = Signal(11);

fn bytes_of(registers: &Registers) -> &[u8] {
    // SAFETY: the structure is plain numbers without gaps.
    unsafe { core::slice::from_raw_parts((&raw const *registers).cast(), size_of::<Registers>()) }
}

fn saved_registers(task: &mut Task) -> Option<&mut Registers> {
    if task.sig_saved.is_null() {
        task.sig_saved = heap::allocate(size_of::<Registers>()).cast::<c_void>();
    }
    // SAFETY: the task owns this memory until it is freed, and its size is that of the registers.
    unsafe { task.sig_saved.cast::<Registers>().as_mut() }
}

/// A handler that leaves with `longjmp` never says that it is done. Its stack pointer shows it.
fn has_left_its_handler(task: &Task, stack: u64) -> bool {
    const DEEPEST: u64 = 8 << 20;
    let entry = task.sig_entry_rsp;
    entry == 0 || stack > entry || stack + DEEPEST < entry
}

fn forget_lost_handler(task: &mut Task, stack: u64, signal: Signal) -> bool {
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    if !has_left_its_handler(task, stack) {
        return false;
    }
    if REPORTS.fetch_add(1, Relaxed) < 4 {
        log!(
            "[signal] the handler for a previous signal never returned through sigreturn (rsp {stack:x} now, {:x} at \
             entry) -- it longjmp'd out. Delivering signal {} rather than killing a process that has a handler for it.",
            task.sig_entry_rsp,
            signal.number()
        );
    }
    task.sig_in = 0;
    true
}

fn enter_native(process: Process, task: &mut Task, now: &mut Registers, signal: Signal) -> Option<()> {
    if task.sig_in != 0 && !forget_lost_handler(task, now.rsp, signal) {
        return None;
    }
    let action = action_of(process, signal);
    let restorer = with(process, |signals| signals.restorer);
    if !action.is_handled() || restorer == 0 {
        return None;
    }
    let uses_other = action.flags & USES_OTHER_STACK != 0 && task.sig_alt_size != 0;
    let top = if uses_other { task.sig_alt_base + task.sig_alt_size } else { now.rsp };
    let mut stack = top.wrapping_sub(RED_ZONE) & !15;
    let mut details = None;
    if action.flags & WANTS_DETAILS != 0 {
        let context = stack.wrapping_sub(size_of::<Registers>() as u64) & !15;
        let info = context.wrapping_sub(32);
        let fault = with(process, |signals| signals.fault);
        let (address, code) = fault.unwrap_or((0, task.sig_q_code));
        let words = [u64::from(signal.0) | u64::from(code.cast_unsigned()) << 32, address, task.sig_q_value];
        if !user::write(context, bytes_of(now)) || !user::write_words(info, &words) {
            return None;
        }
        with(process, |signals| signals.fault = None);
        details = Some((info, context));
        stack = info & !15;
    }
    let entry = stack.wrapping_sub(8);
    if !user::write_words(entry, &[restorer]) {
        return None;
    }
    *saved_registers(task)? = Registers { ..*now };
    (task.sig_uctx, task.sig_in, task.sig_entry_rsp) = (details.map_or(0, |(_, context)| context), 1, entry);
    (now.rsp, now.rip, now.rdi) = (entry, action.handler, signal.0.into());
    if let Some((info, context)) = details {
        (now.rsi, now.rdx) = (info, context);
    }
    Some(())
}

fn enter_handler(process: Process, task: &mut Task, now: &mut Registers, signal: Signal) -> bool {
    if process.is_linux() {
        linux::enter(process, task, now, signal).is_some()
    } else {
        enter_native(process, task, now, signal).is_some()
    }
}

/// Another thread can look at the same signal, and only one of them may act on it.
pub fn take(process: Process, task: &Task, signal: Signal) -> bool {
    [pending_of(task), pending(process)].into_iter().any(|set| signal.is_in(set.fetch_and(!signal.bit(), AcqRel)))
}

pub fn take_sent(process: Process, signal: Signal) -> Sent {
    let (sent, has_more) = with(process, |signals| {
        let sent = signals.queue.find(signal).map(|index| {
            let sent = signals.queue.sent[index];
            signals.queue.remove(index);
            sent
        });
        (sent, signals.queue.find(signal).is_some())
    });
    if has_more {
        pending(process).fetch_or(signal.bit(), AcqRel);
    }
    sent.unwrap_or(Sent { signal, code: 0, value: 0, who: 0 })
}

fn act(process: Process, task: &mut Task, now: &mut Registers, signal: Signal) -> bool {
    let action = action_of(process, signal);
    if action.is_handled() {
        return enter_handler(process, task, now, signal);
    }
    if action.is_ignored() {
        return false;
    }
    if signal.stops_the_process() {
        tracees::stop_with_group(signal.number());
    } else if signal.ends(process) {
        tracees::show_end(signal.number());
        process.end_by_signal(signal.number());
    }
    false
}

fn deliver_to_tracer(process: Process, task: &mut Task, now: &mut Registers) -> bool {
    loop {
        let waiting = (pending(process).load(Acquire) | pending_of(task).load(Acquire)) & !task.sig_blocked;
        let mut waiting = Signal::all().filter(|signal| signal.is_in(waiting));
        let Some(signal) = waiting.find(|&signal| take(process, task, signal)) else { return false };
        let sent = take_sent(process, signal);
        let details = details_of(signal.number(), sent.code, [sent.who, sent.value]);
        let given = tracees::show_signal(now, signal.number(), details);
        die_if_killed(process, now);
        task.note_sent(&sent);
        if Signal::new(given).is_some_and(|given| act(process, task, now, given)) {
            return true;
        }
    }
}

pub fn give(now: &mut Registers, number: i32) {
    if let (Some(process), Some(task), Some(signal)) = (Process::current(), own_task(), Signal::new(number)) {
        act(process, task, now, signal);
    }
}

pub fn show_fault(now: &mut Registers, page_address: u64) -> bool {
    let (Some(process), Some(task)) = (Process::current(), own_task()) else { return false };
    if !tracees::is_traced() {
        return false;
    }
    let signal = signal_of_fault(now, page_address).unwrap_or(BAD_ACCESS);
    let details = details_of(signal.number(), task.lx_fault_code, [task.lx_fault_addr, 0]);
    let given = tracees::show_signal(now, signal.number(), details);
    die_if_killed(process, now);
    if given == signal.number() {
        return false;
    }
    task.lx_fault_valid = 0;
    give(now, given);
    true
}

fn deliver_next(process: Process, task: &mut Task, now: &mut Registers) -> bool {
    let waiting = pending(process).load(Acquire) | pending_of(task).load(Acquire);
    if waiting == 0 || !is_from_ring_3(now) {
        return false;
    }
    if tracees::is_traced() {
        return deliver_to_tracer(process, task, now);
    }
    for signal in Signal::all().filter(|signal| signal.is_in(waiting)) {
        let action = action_of(process, signal);
        if action.is_ignored() {
            take(process, task, signal);
        }
        let is_for_default = process.is_linux() && action.handler == DEFAULT.handler && !signal.is_in(task.sig_blocked);
        if is_for_default && !with(process, |signals| signal.is_in(signals.for_descriptor)) {
            if take(process, task, signal) && send::raise(process, signal) == Outcome::EndsTheCaller {
                process.end_by_signal(signal.number());
            }
            continue;
        }
        if !action.is_handled() || signal.is_in(task.sig_blocked) || !take(process, task, signal) {
            continue;
        }
        let sent = with(process, |signals| signals.queue.find(signal).map(|index| signals.queue.sent[index]));
        task.note_sent(&sent.unwrap_or(Sent { signal, code: 0, value: 0, who: 0 }));
        if !enter_handler(process, task, now, signal) {
            pending(process).fetch_or(signal.bit(), AcqRel);
            return false;
        }
        let has_more = with(process, |signals| {
            if let Some(index) = signals.queue.find(signal).filter(|_| sent.is_some()) {
                signals.queue.remove(index);
            }
            signals.queue.find(signal).is_some()
        });
        if has_more {
            pending(process).fetch_or(signal.bit(), AcqRel);
        }
        return true;
    }
    false
}

fn die_if_killed(process: Process, now: &Registers) {
    if process.is_killed() && is_from_ring_3(now) {
        end_if_killed();
    }
}

pub fn is_any_deliverable() -> bool {
    let (Some(process), Some(task)) = (Process::current(), own_task()) else { return false };
    let waiting = (pending(process).load(Acquire) | pending_of(task).load(Acquire)) & !task.sig_blocked;
    if waiting == 0 {
        return false;
    }
    let is_traced = tracees::is_traced();
    Signal::all().filter(|signal| signal.is_in(waiting)).any(|signal| {
        let action = action_of(process, signal);
        let ends = process.is_linux() && action.handler == DEFAULT.handler && signal.ends(process);
        is_traced || action.is_handled() || ends && !with(process, |signals| signal.is_in(signals.for_descriptor))
    })
}

/// The end of the handler puts `before` back.
pub fn deliver_then_mask(now: &mut Registers, before: u64) -> Option<bool> {
    const INTERRUPTED: u64 = -4i64 as u64;
    let (process, task) = (Process::current()?, own_task()?);
    now.rax = INTERRUPTED;
    (task.lx_frame_mask, task.lx_frame_mask_set) = (before, 1);
    let is_entered = deliver_next(process, task, now);
    task.lx_frame_mask_set = 0;
    if !is_entered {
        task.sig_blocked = before;
    }
    Some(is_entered)
}

fn suspend(now: &mut Registers, mask: u64) -> Option<()> {
    let (process, task) = (Process::current()?, own_task()?);
    let before = change_mask(2, mask);
    loop {
        while !is_any_deliverable() && !process.is_killed() {
            task::block();
            if !process.is_used() {
                return None;
            }
        }
        if !process.is_linux() {
            now.rax = u64::MAX;
            deliver_next(process, task, now);
            task.sig_blocked = before;
            return Some(());
        }
        if deliver_then_mask(now, before)? || process.is_killed() {
            return Some(());
        }
        change_mask(2, mask);
    }
}

pub fn leave_handler(now: &mut Registers) -> Option<()> {
    let (process, task) = (Process::current()?, own_task()?);
    if process.is_linux() {
        linux::leave(task, now);
        return Some(());
    }
    if task.sig_in != 0 && !task.sig_saved.is_null() {
        *now = Registers { ..*saved_registers(task)? };
        (task.sig_uctx, task.sig_in) = (0, 0);
    }
    Some(())
}

fn signal_of_fault(now: &Registers, page_address: u64) -> Option<Signal> {
    const PAGE_FAULT: u64 = 14;
    const WAS_MAPPED: u64 = 1;
    const NOT_MAPPED: i32 = 1;
    const NOT_ALLOWED: i32 = 2;
    let process = Process::current()?;
    if !process.is_linux() {
        if now.int_no == PAGE_FAULT {
            let code = if now.err_code & WAS_MAPPED != 0 { NOT_ALLOWED } else { NOT_MAPPED };
            with(process, |signals| signals.fault = Some((page_address, code)));
        }
        return Some(BAD_ACCESS);
    }
    let is_own = || mappings::has_mapping(process, page_address);
    let (signal, code, address) = match now.int_no {
        0 => (8, 1, now.rip),
        3 => (5, 0x80, 0),
        6 => (4, 2, now.rip),
        PAGE_FAULT if mappings::is_behind_a_file(process, page_address) => (7, 2, page_address),
        PAGE_FAULT => (11, if is_own() { NOT_ALLOWED } else { NOT_MAPPED }, page_address),
        16 | 19 => (8, 0, now.rip),
        17 => (7, 1, page_address),
        11 | 12 => (7, 0x80, 0),
        _ => (11, 0x80, 0),
    };
    if let Some(task) = own_task() {
        (task.lx_fault_addr, task.lx_fault_code, task.lx_fault_signo) = (address, code, signal);
        (task.lx_fault_err, task.lx_fault_trapno) = (now.err_code, now.int_no);
        task.lx_fault_cr2 = if now.int_no == PAGE_FAULT { page_address } else { 0 };
        task.lx_fault_valid = 1;
    }
    Signal::new(signal)
}

pub fn deliver_after_call(now: &mut Registers, interrupted: Option<Interrupted>) {
    let Some(task) = own_task() else { return };
    task.interrupted_call = interrupted.filter(|_| !task.has_entered_handler);
    deliver_pending(now);
    if is_any_deliverable() {
        task.interrupted_call = None;
    }
    linux::start_call_again(task, now);
}

pub fn no_handler_yet() {
    if let Some(task) = own_task() {
        task.has_entered_handler = false;
    }
}

pub fn deliver_pending(now: &mut Registers) -> bool {
    let (Some(process), Some(task)) = (Process::current(), own_task()) else { return false };
    die_if_killed(process, now);
    deliver_next(process, task, now)
}

/// Always answers -1, because only a signal ends the wait.
pub fn wait_with_mask(now: &mut Registers, mask: u64) -> i64 {
    end_if_killed();
    suspend(now, mask & !NEVER_BLOCKED);
    -1
}

pub fn wait_for_one(now: &mut Registers) -> i64 {
    wait_with_mask(now, own_task().map_or(0, |task| task.sig_blocked))
}

pub fn deliver_for_call(now: &mut Registers, signal: i32, code: i32, number: u32) -> bool {
    let (Some(process), Some(task), Some(signal)) = (Process::current(), own_task(), Signal::new(signal)) else {
        return false;
    };
    (task.lx_fault_addr, task.lx_fault_code, task.lx_fault_signo) = (now.rip, code, signal.number());
    (task.lx_fault_err, task.lx_fault_trapno, task.lx_fault_cr2) = (0, 0, 0);
    (task.lx_fault_number, task.lx_fault_valid) = (number, 1);
    enter_handler(process, task, now, signal)
}

pub fn deliver_for_fault(now: &mut Registers, page_address: u64) -> bool {
    let signal = signal_of_fault(now, page_address).unwrap_or(BAD_ACCESS);
    let (Some(process), Some(task)) = (Process::current(), own_task()) else { return false };
    enter_handler(process, task, now, signal)
}
