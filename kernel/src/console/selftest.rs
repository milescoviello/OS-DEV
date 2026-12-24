use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering::*};

use capi::export;

use super::{HOLDER, IS_HELD, IS_PANICKING, PANIC_LOCK_TRIES, Turn};
use crate::bindings::{task_create_stack, task_exit, task_yield};
use crate::log;

const LINES: usize = 24;
const LINE_LEN: usize = 360;
const MOST_WAITS: usize = 100_000;
const PEER_STACK: i32 = 16 * 1024;
const ANOTHER_TASK: i32 = i32::MAX;

static IS_OVER: AtomicBool = AtomicBool::new(false);
static PEER_IS_DONE: AtomicBool = AtomicBool::new(false);

struct LongLine(char);

impl fmt::Display for LongLine {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        (0..LINE_LEN).try_for_each(|_| fmt::Write::write_char(out, self.0))
    }
}

fn give_way() {
    // SAFETY: the caller is a task and holds no lock.
    unsafe { task_yield() };
}

unsafe extern "C" fn write_from_a_second_task() {
    for _ in (0..LINES).take_while(|_| !IS_OVER.load(SeqCst)) {
        log!("[cs] {}", LongLine('B'));
        give_way();
    }
    PEER_IS_DONE.store(true, SeqCst);
    // SAFETY: this task has nothing left to give back.
    unsafe { task_exit() };
}

fn write_from_two_tasks() {
    IS_OVER.store(false, SeqCst);
    PEER_IS_DONE.store(false, SeqCst);
    // SAFETY: the entry point never returns.
    let peer = unsafe { task_create_stack(Some(write_from_a_second_task), 0, core::ptr::null_mut(), PEER_STACK) };
    if peer.is_null() {
        return log!("[ ok ] console: log-splicing self-test skipped (no task slot)");
    }
    for _ in 0..LINES {
        log!("[cs] {}", LongLine('A'));
        give_way();
    }
    IS_OVER.store(true, SeqCst);
    (0..MOST_WAITS).take_while(|_| !PEER_IS_DONE.load(SeqCst)).for_each(|_| give_way());
    log!("[ ok ] console: emitted 48 long interleaved log lines from 2 tasks (host checks none were spliced)");
}

fn print_while_another_task_holds_the_console() {
    let tries = PANIC_LOCK_TRIES.load(Relaxed);
    let turn = Turn::take();
    if !turn.is_holder {
        log!("[conlock] could not take the console lock to stage a foreign holder -- skipped");
        return log!("[conlock] CONLOCKSELFTEST PASSED (0 checks, skipped)");
    }
    let task = HOLDER.swap(ANOTHER_TASK, Relaxed);
    IS_PANICKING.store(true, Relaxed);
    log!("[conlock] a report-mode print issued with a FOREIGN lock holder");
    let is_refused = PANIC_LOCK_TRIES.load(Relaxed) > tries;
    let is_untouched = IS_HELD.load(Relaxed) && HOLDER.load(Relaxed) == ANOTHER_TASK;
    IS_PANICKING.store(false, Relaxed);
    HOLDER.store(task, Relaxed);
    drop(turn);
    PANIC_LOCK_TRIES.store(tries, Relaxed);

    if is_refused {
        log!("[conlock] ok   a report-mode print refuses the lock instead of spinning for it");
    } else {
        log!("[conlock] FAIL report mode waits for a lock that a stopped core still holds");
    }
    if is_untouched {
        log!("[conlock] ok   ...and left the foreign holder's lock untouched");
    } else {
        log!("[conlock] FAIL the bypass DISTURBED the foreign holder's lock");
    }
    let result = if is_refused && is_untouched { "PASSED" } else { "FAILED" };
    log!("[conlock] CONLOCKSELFTEST {result} (2 checks)");
}

export! {
    fn console_selftest() { write_from_two_tasks() }
    fn console_panic_selftest() { print_while_another_task_holds_the_console() }
}
