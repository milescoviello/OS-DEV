use core::ffi::{c_int, c_long, c_void};
use core::sync::atomic::{AtomicU32, Ordering::*};

use capi::export;

use super::settings::change_mask;
use super::{NEVER_BLOCKED, Signal, action_of, linux, own_task, pending, pending_of, with};
use crate::bindings::{app_kill_check, app_owns_address, registers};
use crate::cpu::is_from_ring_3;
use crate::memory::heap;
use crate::processes::Process;
use crate::task::Task;
use crate::{log, task, user};

const RED_ZONE: u64 = 128;
const WANTS_DETAILS: u32 = 1 << 2;
pub const USES_OTHER_STACK: u32 = 1 << 27;
const BAD_ACCESS: Signal = Signal(11);

fn bytes_of(registers: &registers) -> &[u8] {
    // SAFETY: the structure is plain numbers without gaps.
    unsafe { core::slice::from_raw_parts((&raw const *registers).cast(), size_of::<registers>()) }
}

fn saved_registers(task: &mut Task) -> Option<&mut registers> {
    if task.sig_saved.is_null() {
        task.sig_saved = heap::allocate(size_of::<registers>()).cast::<c_void>();
    }
    // SAFETY: the task owns this memory until it is freed, and its size is that of the registers.
    unsafe { task.sig_saved.cast::<registers>().as_mut() }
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

fn enter_native(process: Process, task: &mut Task, now: &mut registers, signal: Signal) -> Option<()> {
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
        let context = stack.wrapping_sub(size_of::<registers>() as u64) & !15;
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
    *saved_registers(task)? = registers { ..*now };
    (task.sig_uctx, task.sig_in, task.sig_entry_rsp) = (details.map_or(0, |(_, context)| context), 1, entry);
    (now.rsp, now.rip, now.rdi) = (entry, action.handler, signal.0.into());
    if let Some((info, context)) = details {
        (now.rsi, now.rdx) = (info, context);
    }
    Some(())
}

fn enter_handler(process: Process, task: &mut Task, now: &mut registers, signal: Signal) -> bool {
    if process.is_linux() {
        linux::enter(process, task, now, signal).is_some()
    } else {
        enter_native(process, task, now, signal).is_some()
    }
}

fn forget(process: Process, task: &Task, signal: Signal) {
    pending(process).fetch_and(!signal.bit(), AcqRel);
    pending_of(task).fetch_and(!signal.bit(), AcqRel);
}

fn deliver_next(process: Process, task: &mut Task, now: &mut registers) -> bool {
    let waiting = pending(process).load(Acquire) | pending_of(task).load(Acquire);
    if waiting == 0 || !is_from_ring_3(now) {
        return false;
    }
    for signal in Signal::all().filter(|signal| signal.is_in(waiting)) {
        let action = action_of(process, signal);
        if action.is_ignored() {
            forget(process, task, signal);
        }
        if !action.is_handled() || signal.is_in(task.sig_blocked) {
            continue;
        }
        let sent = with(process, |signals| signals.queue.find(signal).map(|index| signals.queue.sent[index]));
        (task.sig_q_code, task.sig_q_value) = sent.map_or((0, 0), |sent| (sent.code, sent.value));
        if !enter_handler(process, task, now, signal) {
            return false;
        }
        let is_last = with(process, |signals| {
            if let Some(index) = signals.queue.find(signal).filter(|_| sent.is_some()) {
                signals.queue.remove(index);
            }
            signals.queue.find(signal).is_none()
        });
        if is_last {
            forget(process, task, signal);
        }
        return true;
    }
    false
}

fn die_if_killed(process: Process, now: &registers) {
    let (is_killed, signal) = process.get(|program| (program.kill != 0, program.kill_sig));
    if is_killed && signal != 0 && is_from_ring_3(now) {
        process.set(|program| {
            if program.exit_code == 0 {
                program.exit_code = 128 + signal
            }
        });
        // SAFETY: the task was on its way back to its program, so it holds nothing.
        unsafe { app_kill_check() };
    }
}

fn is_any_deliverable() -> bool {
    let (Some(process), Some(task)) = (Process::current(), own_task()) else { return false };
    let waiting = (pending(process).load(Acquire) | pending_of(task).load(Acquire)) & !task.sig_blocked;
    Signal::all().any(|signal| signal.is_in(waiting) && action_of(process, signal).is_handled())
}

fn suspend(now: &mut registers, mask: u64) -> Option<()> {
    const INTERRUPTED: u64 = -4i64 as u64;
    let (process, task) = (Process::current()?, own_task()?);
    let before = change_mask(2, mask);
    while !is_any_deliverable() && process.get(|program| program.kill == 0) {
        task::block();
        if !process.is_used() {
            return None;
        }
    }
    if process.is_linux() {
        now.rax = INTERRUPTED;
        (task.lx_frame_mask, task.lx_frame_mask_set) = (before, 1);
        let is_entered = deliver_next(process, task, now);
        task.lx_frame_mask_set = 0;
        if !is_entered {
            task.sig_blocked = before;
        }
    } else {
        now.rax = u64::MAX;
        deliver_next(process, task, now);
        task.sig_blocked = before;
    }
    Some(())
}

fn leave_handler(now: &mut registers) -> Option<()> {
    let (process, task) = (Process::current()?, own_task()?);
    if process.is_linux() {
        linux::leave(task, now);
        return Some(());
    }
    if task.sig_in != 0 && !task.sig_saved.is_null() {
        *now = registers { ..*saved_registers(task)? };
        (task.sig_uctx, task.sig_in) = (0, 0);
    }
    Some(())
}

fn signal_of_fault(now: &registers, page_address: u64) -> Option<Signal> {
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
    // SAFETY: only looks the address up.
    let is_own = || unsafe { app_owns_address(process.as_ptr(), page_address) } != 0;
    let (signal, code, address) = match now.int_no {
        0 => (8, 1, now.rip),
        6 => (4, 2, now.rip),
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

export! {
    fn app_signal_deliverable() -> c_int { is_any_deliverable().into() }
}

export! {
    unsafe fn app_fault_signal(now: *mut registers, page_address: u64) -> c_int {
        signal_of_fault(&*now, page_address).unwrap_or(BAD_ACCESS).number()
    }
    unsafe fn app_signal_deliver(now: *mut registers, number: c_int) -> c_int {
        let (Some(process), Some(task), Some(signal)) = (Process::current(), own_task(), Signal::new(number)) else {
            return 0;
        };
        enter_handler(process, task, &mut *now, signal).into()
    }
    unsafe fn app_deliver_pending(now: *mut registers) -> c_int {
        let (Some(process), Some(task)) = (Process::current(), own_task()) else { return 0 };
        die_if_killed(process, &*now);
        deliver_next(process, task, &mut *now).into()
    }
    unsafe fn app_sigreturn(now: *mut registers) { leave_handler(&mut *now); }
    unsafe fn app_sigsuspend(now: *mut registers, mask: u64) -> c_long {
        suspend(&mut *now, mask & !NEVER_BLOCKED);
        -1
    }
    unsafe fn app_pause(now: *mut registers) -> c_long {
        suspend(&mut *now, own_task().map_or(0, |task| task.sig_blocked));
        -1
    }
}
