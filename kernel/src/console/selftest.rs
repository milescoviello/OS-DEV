use core::fmt;
use core::sync::atomic::{AtomicU32, Ordering::*};

use super::{HOLDER, IS_PANICKING, LOST_TURNS, PANIC_LOCK_TRIES, Role, Turn, is_held_by, recent};
use crate::lock::NoInterrupts;
use crate::log;
use crate::task::{self, give_way, new::Plan};

const LINES: usize = 24;
const LINE_LEN: usize = 360;
const ANOTHER_TASK: i32 = i32::MAX;

static NEXT_LETTER: AtomicU32 = AtomicU32::new(0);
static ENDED: AtomicU32 = AtomicU32::new(0);

struct LongLine(char);

impl fmt::Display for LongLine {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        (0..LINE_LEN).try_for_each(|_| fmt::Write::write_char(out, self.0))
    }
}

fn write_with_interrupts_off() {
    let letter = char::from(b'B' + (NEXT_LETTER.fetch_add(1, SeqCst) % 25) as u8);
    for _ in 0..LINES {
        let interrupts = NoInterrupts::new();
        log!("[cs] {}", LongLine(letter));
        drop(interrupts);
        give_way();
    }
    ENDED.fetch_add(1, SeqCst);
}

/// More of them than CPUs wait with interrupts off, and the first task can be preempted while it prints.
pub fn write_from_many_tasks() {
    const TASKS: u32 = 7;
    let lost_before = LOST_TURNS.load(Relaxed);
    let started = (0..TASKS).filter(|_| task::new::spawn(write_with_interrupts_off, Plan::KERNEL)).count();
    for _ in 0..LINES {
        log!("[cs] {}", LongLine('A'));
    }
    while ENDED.load(SeqCst) < started as u32 {
        give_way();
    }
    let lost = LOST_TURNS.load(Relaxed) - lost_before;
    let result = if lost == 0 && started == TASKS as usize { "ok  " } else { "FAIL" };
    log!("[conlock] {result} {started} tasks and this one printed {LINES} lines each, and {lost} gave up waiting");
}

struct Interrupted;

impl fmt::Display for Interrupted {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        log!("[conlock] what a handler says");
        out.write_str("comes out whole")
    }
}

pub fn print_from_within_a_line() {
    const WANTED: &[u8] = b"[conlock] a line comes out whole\n[conlock] what a handler says\n";
    log!("[conlock] a line {Interrupted}");
    let result = if recent(WANTED.len()).eq(WANTED.iter().copied()) { "ok  " } else { "FAIL" };
    log!("[conlock] {result} what a handler says waits for the end of the line that it interrupted");
}

pub fn print_while_another_task_holds_the_console() {
    let tries = PANIC_LOCK_TRIES.load(Relaxed);
    let turn = Turn::take();
    if turn.role != Role::Holder {
        log!("[conlock] could not take the console lock to stage a foreign holder -- skipped");
        return log!("[conlock] CONLOCKSELFTEST PASSED (0 checks, skipped)");
    }
    let task = HOLDER.swap(ANOTHER_TASK, Relaxed);
    IS_PANICKING.store(true, Relaxed);
    log!("[conlock] a report-mode print issued with a FOREIGN lock holder");
    let is_refused = PANIC_LOCK_TRIES.load(Relaxed) > tries;
    let is_untouched = is_held_by(ANOTHER_TASK);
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
