use core::arch::{asm, naked_asm};

use super::queue::{QUEUE, remove};
use super::*;
use crate::cpu::{local_apic, segments};
use crate::{console, cpu, log};

pub const STACK_MARK: u64 = 0x9E3B_8A7C_5D6F_1024;

pub static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

/// # Safety
/// `saved` can be written, and `next` was saved here or built by `new_stack`.
#[cfg(not(test))]
#[unsafe(naked)]
unsafe extern "C" fn change_stack(saved: *mut u64, next: u64) {
    naked_asm!(
        "push rbx",
        "push rbp",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbp",
        "pop rbx",
        "ret",
    )
}

#[cfg(test)]
unsafe extern "C" fn change_stack(_: *mut u64, _: u64) {}

#[cfg(not(test))]
pub fn use_tables(root: u64) {
    this_cpu().root.store(root, Relaxed);
    // SAFETY: every address space holds the kernel's own mappings.
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags)) };
}

#[cfg(test)]
pub fn use_tables(root: u64) {
    this_cpu().root.store(root, Relaxed);
}

pub fn uses_tables(cpu: usize, root: u64) -> bool {
    const FLAGS: u64 = 0xFFF;
    (CPUS[cpu].root.load(Relaxed) ^ root) & !FLAGS == 0
}

pub fn root_of(task: &Task) -> u64 {
    if task.cr3 == 0 { KERNEL_ROOT.load(Relaxed) } else { task.cr3 }
}

fn check_stack(task: &Task) {
    if task.stack_base == 0 {
        return;
    }
    let lowest = core::ptr::with_exposed_provenance::<u64>(task.stack_base as usize);
    // SAFETY: a task's stack stays mapped while the task exists.
    if unsafe { lowest.read_volatile() } != STACK_MARK {
        log!("\n*** KERNEL STACK OVERFLOW (task {}): canary at {lowest:p} clobbered ***", task.id);
        log!("    a deep call chain overran the task's kernel stack; system halted.");
        cpu::halt();
    }
}

/// # Safety
/// Interrupts are off, the queue is not locked, and `next` is this CPU's current task now.
unsafe fn enter(next: &Task) {
    let root = root_of(next);
    if root != 0 && root != this_cpu().root.load(Relaxed) {
        use_tables(root);
    }
    if next.kstack_top != 0 {
        segments::set_kernel_stack(next.kstack_top);
    }
    float_state::load(next);
    thread_pointer::load(next.fs_base);
    thread_pointer::load_second(next.gs_base);
    watchpoints::load_for(next);
}

/// # Safety
/// Interrupts are off, and the caller holds no lock.
pub unsafe fn switch(least_charge: u64) {
    let mut queue = QUEUE.lock();
    let here = this_cpu();
    let running = here.current.load(Relaxed);
    // SAFETY: tasks on the ring are not freed while the queue is locked, and the two tasks here stay on it or stay
    // allocated until the switch is over.
    unsafe {
        check_stack(&*running);
        let now = timer::ns();
        queue.charge(&mut *running, now, least_charge);
        let next = match queue.choose(running) {
            Some(next) => next,
            None if (*running).state == RUNNING || (*running).state == READY => return,
            None => here.idle.load(Relaxed),
        };
        if next.is_null() || next == running {
            return;
        }
        let was_running = (*running).state == RUNNING;
        if !was_running {
            (*running).nvcsw += 1;
        }
        here.before.store(if was_running { running } else { null_mut() }, Release);
        here.leaving.store(running, Release);

        (*next).state = RUNNING;
        let ready_since = core::mem::take(&mut (*next).ready_since);
        if ready_since != 0 {
            (*next).rq_wait_ms += timer::ms() - ready_since;
        }
        here.current.store(next, Release);
        if next != here.idle.load(Relaxed) {
            local_apic::has_task();
        }
        here.has_just_switched.store(true, Relaxed);
        queue.switches += 1;
        (*next).last_in = now;
        (*next).in_since_cycle = cpu::time_stamp();
        (*next).nswitch += 1;
        drop(queue);

        float_state::save(&*running);
        enter(&*next);
        change_stack(&raw mut (*running).rsp, (*next).rsp);
    }
    finish();
}

/// Runs on the new task's stack, so the old task's registers are saved and its stack is free. This may be another CPU
/// than the one where the new task last ran.
pub fn finish() {
    let here = this_cpu();
    let dead = here.dying.swap(null_mut(), AcqRel);
    if !dead.is_null() {
        // SAFETY: a dead task is freed only after this is set.
        unsafe { core::sync::atomic::AtomicI32::from_ptr(&raw mut (*dead).off_cpu) }.store(1, Release);
    }
    let can_run = {
        let queue = QUEUE.lock();
        let left = here.leaving.swap(null_mut(), AcqRel);
        let was_preempted = !here.before.swap(null_mut(), AcqRel).is_null();
        // SAFETY: this CPU was using the task until now, so it is still on the ring, and stays there under the lock.
        unsafe { left.as_mut() }.is_some_and(|left| queue.let_go(left, was_preempted))
    };
    if can_run {
        local_apic::poke_an_idle_cpu(|_| true);
    }
}

/// # Safety
/// The running task has nothing left to give back and is not the only one.
pub unsafe fn leave() {
    core::mem::forget(NoInterrupts::new());
    let queue = QUEUE.lock();
    let here = this_cpu();
    let dead = here.current.load(Relaxed);
    // SAFETY: as in `switch`.
    unsafe {
        (*dead).count_cycles();
        (*dead).state = DEAD;
        let first = (*dead).next;
        remove(dead);
        let next = queue.choose_ready(first).unwrap_or(here.idle.load(Relaxed));
        (*next).state = RUNNING;
        here.current.store(next, Release);
        (*next).last_in = timer::ns();
        (*next).in_since_cycle = cpu::time_stamp();
        (*next).nswitch += 1;
        here.dying.store(dead, Release);
        drop(queue);
        enter(&*next);
        change_stack(&raw mut (*dead).rsp, (*next).rsp);
    }
}

pub fn exit() -> ! {
    // SAFETY: whoever owns the task frees its memory once it is off this CPU.
    unsafe { leave() };
    cpu::halt()
}

/// It costs a turn, so that a task which only does this cannot keep out one that holds what it waits for.
pub fn give_way() {
    let _interrupts = NoInterrupts::new();
    // SAFETY: interrupts are off.
    unsafe { switch(timer::NS_PER_MS) };
}

/// For the own loop of a CPU, which has nothing to do and must not take time from tasks that have.
pub fn give_way_to_all() -> bool {
    let _interrupts = NoInterrupts::new();
    let queue = QUEUE.lock();
    // SAFETY: the queue is locked and the running task is on it.
    let is_needed = unsafe { queue.put_last(this_cpu().current.load(Relaxed)) };
    drop(queue);
    if is_needed {
        // SAFETY: interrupts are off.
        unsafe { switch(0) };
    }
    is_needed
}

/// A task that has just got this CPU keeps it until the next tick. A tick that is overdue, because the task before it had
/// interrupts off, would take the CPU away again before the new one runs a single instruction.
pub fn tick() {
    if !this_cpu().has_just_switched.swap(false, Relaxed) {
        reschedule();
    }
}

pub fn reschedule() {
    if !this_cpu().current.load(Relaxed).is_null() && !console::is_held_by(id()) {
        stop::stop_or_pause_if_asked();
        // SAFETY: called from interrupt handlers, where interrupts are off.
        unsafe { switch(0) };
    }
}

pub fn change_tables(root: u64) {
    let _interrupts = NoInterrupts::new();
    with_current((), |task| task.cr3 = root);
    use_tables(root);
}
