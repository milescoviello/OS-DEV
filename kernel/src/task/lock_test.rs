use core::ffi::c_void;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

use super::new::{Plan, create};
use super::{cycles_used, sleep_ms, switch};
use crate::cpu;
use crate::lock::{NoInterrupts, TaskLock};
use crate::{log, timer};

static LOCK: TaskLock<()> = TaskLock::new(());
static IS_WAITING: AtomicBool = AtomicBool::new(false);
static IS_DONE: AtomicBool = AtomicBool::new(false);
static CYCLES_USED: AtomicU64 = AtomicU64::new(0);
const HELD_MS: u64 = 40;

unsafe extern "C" fn wait_as_a_system_call_does(_: *mut c_void) {
    let interrupts = NoInterrupts::new();
    IS_WAITING.store(true, Release);
    let before = cycles_used();
    drop(LOCK.lock());
    CYCLES_USED.store(cycles_used() - before, Release);
    drop(interrupts);
    IS_DONE.store(true, Release);
    switch::exit();
}

pub fn test() {
    let lock = LOCK.lock();
    let plan = Plan { affinity: 1 << cpu::this(), ..Plan::KERNEL };
    // SAFETY: the task takes no argument.
    if unsafe { create(wait_as_a_system_call_does, null_mut(), plan) }.is_null() {
        return log!("[FAIL] lock: no memory for a second task");
    }
    while !IS_WAITING.load(Acquire) {
        cpu::wait_for_interrupt();
    }
    sleep_ms(HELD_MS);
    drop(lock);
    while !IS_DONE.load(Acquire) {
        sleep_ms(1);
    }
    log!("[ ok ] lock: a holder that can run only here goes on while a task without interrupts waits for it");
    let used_ms = timer::ns_of_cycles(CYCLES_USED.load(Acquire)) / 1_000_000;
    let result = if used_ms < HELD_MS / 2 { " ok " } else { "FAIL" };
    log!("[{result}] lock: a task that waited {HELD_MS} ms for it used {used_ms} ms of its CPU");
}
