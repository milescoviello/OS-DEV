use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*, fence};

use super::tables::forget_all;
use crate::cpu::{self, MOST_CPUS, local_apic, this, time_stamp};
use crate::lock::NoInterrupts;
use crate::{log, task, timer};

/// A virtual CPU stands still while its host does something else. The clock would stand still too when this CPU counts the
/// ticks and has its interrupts off, so the wait is measured in cycles.
const MOST_MS: u64 = 1000;
const LEAST_CYCLES_PER_MS: u64 = 1_000_000;
const TEST_MS: u64 = 10;
/// A real CPU can take an interrupt at any time and pay by itself, so the self-test asks one that does not exist.
const NOBODY: usize = MOST_CPUS;

/// A CPU that does not answer in time still has its flush to do, and does it at its next timer tick.
static OWES_FLUSH: [AtomicBool; MOST_CPUS + 1] = [const { AtomicBool::new(false) }; MOST_CPUS + 1];
static IS_ASKING: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicU64 = AtomicU64::new(0);

fn others(is_asked: impl Fn(usize) -> bool) -> impl Iterator<Item = (usize, &'static AtomicBool)> {
    let this = this();
    OWES_FLUSH.iter().enumerate().filter(move |(cpu, _)| *cpu != this && is_asked(*cpu))
}

fn owing() -> usize {
    others(|_| true).filter(|(_, owes)| owes.load(Acquire)).count()
}

pub fn pay() {
    if OWES_FLUSH[this()].swap(false, AcqRel) {
        forget_all();
    }
}

/// The CPU that this one waits for may itself wait until every CPU has forgotten a page.
pub fn spin() {
    pay();
    spin_loop();
}

fn ask(is_asked: impl Fn(usize) -> bool, interrupts_them: bool, most_ms: u64) -> bool {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    // The changed tables come before the look at who uses them, or a CPU that just begins to could be missed.
    fence(SeqCst);
    if others(&is_asked).next().is_none() {
        return true;
    }
    // A task that is stopped while it has its turn would keep it from the next task on this CPU for good.
    let _interrupts = NoInterrupts::new();
    // Two CPUs that ask each other at once would both wait, so each keeps answering while it waits for its turn.
    while IS_ASKING.swap(true, Acquire) {
        spin();
    }
    pay();
    for (cpu, owes) in others(&is_asked) {
        owes.store(true, Release);
        if interrupts_them {
            local_apic::ask_to_flush(cpu);
        }
    }
    ASKED.fetch_add(1, Relaxed);
    let end = time_stamp() + most_ms * timer::cycles_per_ms().max(LEAST_CYCLES_PER_MS);
    while owing() > 0 && time_stamp() < end {
        spin_loop();
    }
    let left = owing();
    if left > 0 && interrupts_them && !IS_REPORTED.swap(true, Relaxed) {
        log!(
            "[vmm] TLB shootdown timed out waiting for {left} core(s) -- they still OWE a flush and will take it on \
             their next kernel entry or timer tick"
        );
    }
    IS_ASKING.store(false, Release);
    left == 0
}

pub fn others_forget() -> bool {
    ask(|cpu| cpu < cpu::count(), true, MOST_MS)
}

/// A CPU forgets a program's pages when it goes on to other tables, so only those that use these now are asked.
pub fn others_forget_pages_of(root: u64) -> bool {
    ask(|cpu| cpu < cpu::count() && task::uses_tables(cpu, root), true, MOST_MS)
}

pub fn count() -> u64 {
    ASKED.load(Relaxed)
}

pub fn test() -> bool {
    if cpu::count() == 1 {
        log!("[tlbtest] single core: nothing to shoot down (skipped)");
        log!("[tlbtest] TLBSELFTEST PASSED (0 check(s), uniprocessor)");
        return true;
    }
    let mut failures = 0;
    let mut check = |is_right: bool, what: &str| {
        log!("[tlbtest] {} {what}", if is_right { "ok  " } else { "FAIL" });
        failures += u32::from(!is_right);
    };
    // A tick on this CPU pays what it owes, and others would wait for the one that never answers.
    let interrupts = NoInterrupts::new();
    let own = &OWES_FLUSH[this()];
    pay();
    check(!own.load(Relaxed), "a discharged core owes nothing");
    own.store(true, Relaxed);
    pay();
    check(!own.load(Relaxed), "vmm_tlb_discharge pays this core's own debt");
    let start = time_stamp();
    check(!ask(|cpu| cpu == NOBODY, false, TEST_MS), "a shootdown nobody answered reports failure, not success");
    let is_whole_wait = time_stamp() - start >= TEST_MS * timer::cycles_per_ms();
    check(is_whole_wait, "it waited for as long as it was told to");
    let still_owes = OWES_FLUSH[NOBODY].swap(false, AcqRel);
    check(still_owes, "a core that did not answer still owes a flush after the timeout");
    drop(interrupts);
    if failures == 0 {
        log!("[tlbtest] TLBSELFTEST PASSED (5 checks)");
    } else {
        log!("[tlbtest] TLBSELFTEST FAILED ({failures})");
    }
    failures == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpu_that_waits_for_a_device_answers_the_others() {
        let _turn = cpu::TEST_TURN.lock();
        OWES_FLUSH[this()].store(true, Relaxed);
        let mut looks = 0..2;
        assert_eq!(timer::poll(1000, || (looks.next() == Some(1)).then_some(())), Some(()));
        assert!(!OWES_FLUSH[this()].load(Relaxed));
    }
}
