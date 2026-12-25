use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};

use crate::cpu;
use crate::task::{self, new::Plan, threads::run_in_parallel};
use crate::{log, timer};

pub fn test_threads() {
    const THREADS: usize = 4;
    const STEPS: u64 = 200_000;
    log!("[smpthreadtest] spawning {THREADS} real kernel threads across cores...");
    let counter = AtomicU64::new(0);
    let cpus = [const { AtomicUsize::new(0) }; THREADS];
    run_in_parallel::<THREADS>(&|index| {
        cpus[index].store(cpu::this(), SeqCst);
        for step in 0..STEPS {
            counter.fetch_add(1, SeqCst);
            if step.is_multiple_of(4096) {
                task::give_way();
            }
        }
    });
    let mut used = 0_u64;
    for (index, cpu) in cpus.iter().map(|cpu| cpu.load(SeqCst)).enumerate() {
        used |= 1 << cpu;
        log!("[smpthreadtest]   thread {index} ran on core apic={cpu}");
    }
    let (count, wanted) = (counter.load(SeqCst), THREADS as u64 * STEPS);
    let verdict = if count == wanted { "OK" } else { "MISMATCH" };
    let cores = used.count_ones();
    log!("[smpthreadtest] counter={count} (want {wanted}), {cores} distinct core(s) used: {verdict}");
}

static COUNTER: AtomicU64 = AtomicU64::new(0);
static USED_CPUS: AtomicU64 = AtomicU64::new(0);
static ENDED: AtomicUsize = AtomicUsize::new(0);
const STEPS: u64 = 1_500_000;

fn count() {
    for step in 0..STEPS {
        COUNTER.fetch_add(1, SeqCst);
        if step.is_multiple_of(8192) {
            USED_CPUS.fetch_or(1 << cpu::this(), SeqCst);
        }
    }
    ENDED.fetch_add(1, SeqCst);
}

pub fn test_scheduler() {
    const TASKS: usize = 8;
    const MOST_MS: u64 = 30_000;
    log!("[smpschedtest] spawning {TASKS} ordinary (pin_core=-1) tasks via the GENERAL scheduler...");
    for _ in 0..TASKS {
        task::new::spawn(count, Plan::KERNEL);
    }
    let end = timer::ms() + MOST_MS;
    while ENDED.load(SeqCst) < TASKS && timer::ms() < end {
        task::give_way();
    }
    let (count, wanted, used) = (COUNTER.load(SeqCst), TASKS as u64 * STEPS, USED_CPUS.load(SeqCst));
    let (cores, online) = (used.count_ones(), cpu::count());
    let is_right = count == wanted && ENDED.load(SeqCst) == TASKS && (online <= 1 || cores > 1);
    log!(
        "[smpschedtest] counter={count} (want {wanted}), {cores} distinct core(s) used (mask={used:#x}, {online} \
         online): {}",
        if is_right { "OK" } else { "FAIL" }
    );
}
