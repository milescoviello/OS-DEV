use core::ffi::{c_int, c_ulong};
use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

use capi::export;

use super::tables::forget_all;
use crate::bindings::{smp_cpu_count, smp_current_cpu, smp_send_tlb_shootdown_ipi};
use crate::log;

const CPUS: usize = 32;
const MOST_POLLS: u32 = 2_000_000;
const TEST_POLLS: u32 = 2000;

/// A CPU that does not answer in time still has its flush to do, and does it at its next timer tick.
static OWES_FLUSH: [AtomicBool; CPUS] = [const { AtomicBool::new(false) }; CPUS];
static IS_ASKING: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicU64 = AtomicU64::new(0);

fn this() -> usize {
    // SAFETY: only reads which CPU runs this.
    unsafe { smp_current_cpu() as usize % CPUS }
}

fn others() -> impl Iterator<Item = &'static AtomicBool> {
    // SAFETY: the count changes only while the CPUs start, before anything here runs.
    let count = unsafe { smp_cpu_count } as usize;
    let this = this();
    OWES_FLUSH.iter().take(count).enumerate().filter(move |(cpu, _)| *cpu != this).map(|(_, owes)| owes)
}

fn owing() -> usize {
    others().filter(|owes| owes.load(Acquire)).count()
}

pub fn pay() {
    if OWES_FLUSH[this()].swap(false, AcqRel) {
        forget_all();
    }
}

fn ask_others(interrupts_them: bool, polls: u32) -> bool {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    if others().next().is_none() {
        return true;
    }
    // Two CPUs that ask each other at once would both wait, so each keeps answering while it waits for its turn.
    while IS_ASKING.swap(true, Acquire) {
        pay();
        spin_loop();
    }
    pay();
    others().for_each(|owes| owes.store(true, Release));
    ASKED.fetch_add(1, Relaxed);
    if interrupts_them {
        // SAFETY: the handler only flushes.
        unsafe { smp_send_tlb_shootdown_ipi() };
    }
    let _ = (0..polls).take_while(|_| owing() > 0).map(|_| spin_loop()).count();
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

fn test() -> bool {
    let count = others().count();
    if count == 0 {
        log!("[tlbtest] single core: nothing to shoot down (skipped)");
        log!("[tlbtest] TLBSELFTEST PASSED (0 check(s), uniprocessor)");
        return true;
    }
    let mut failures = 0;
    let mut check = |is_right: bool, what: &str| {
        log!("[tlbtest] {} {what}", if is_right { "ok  " } else { "FAIL" });
        failures += u32::from(!is_right);
    };
    let own = &OWES_FLUSH[this()];
    pay();
    check(!own.load(Relaxed), "a discharged core owes nothing");
    own.store(true, Relaxed);
    pay();
    check(!own.load(Relaxed), "vmm_tlb_discharge pays this core's own debt");
    check(!ask_others(false, TEST_POLLS), "a shootdown nobody answered reports failure, not success");
    check(owing() == count, "every non-acking core still owes a flush after the timeout");
    if failures == 0 {
        log!("[tlbtest] TLBSELFTEST PASSED (4 checks)");
    } else {
        log!("[tlbtest] TLBSELFTEST FAILED ({failures})");
    }
    failures == 0
}

export! {
    fn vmm_tlb_shootdown() -> c_int { ask_others(true, MOST_POLLS).into() }
    fn vmm_tlb_discharge() { pay() }
    fn vmm_tlb_shootdown_count() -> c_ulong { ASKED.load(Relaxed) }
    fn vmm_tlb_selftest() -> c_int { (!test()).into() }
}
