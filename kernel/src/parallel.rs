use core::hint::spin_loop;
use core::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering::*};

use crate::cpu::{self, MOST_CPUS, local_apic};
use crate::lock::{Lock, TaskLock};
use crate::log;

const PARTS_PER_CPU: usize = 4;
const MOST_PARTS: usize = 64;

type Work = &'static (dyn Fn(usize) + Sync);

struct Pool {
    work: Option<Work>,
    next: usize,
    parts: usize,
}

static POOL: Lock<Pool> = Lock::new(Pool { work: None, next: 0, parts: 0 });
static DONE: AtomicUsize = AtomicUsize::new(0);
static TURN: TaskLock<()> = TaskLock::new(());

#[unsafe(no_mangle)]
static smp_selftest_cores: AtomicI32 = AtomicI32::new(0);
#[unsafe(no_mangle)]
static smp_selftest_ok: AtomicI32 = AtomicI32::new(0);

pub fn test_result() -> (i32, bool) {
    (smp_selftest_cores.load(Relaxed), smp_selftest_ok.load(Relaxed) != 0)
}

pub fn has_work() -> bool {
    let pool = POOL.lock();
    pool.next < pool.parts
}

fn run_one() -> bool {
    let mut pool = POOL.lock();
    let (Some(work), part) = (pool.work, pool.next) else { return false };
    if part >= pool.parts {
        return false;
    }
    pool.next += 1;
    drop(pool);
    work(part);
    DONE.fetch_add(1, Release);
    true
}

pub fn help() {
    while run_one() {}
}

fn run(parts: usize, work: &(dyn Fn(usize) + Sync)) {
    let _turn = TURN.lock();
    // SAFETY: nobody uses the reference after the last part is done, and this function waits for that.
    let work = unsafe { core::mem::transmute::<&(dyn Fn(usize) + Sync), Work>(work) };
    DONE.store(0, Relaxed);
    *POOL.lock() = Pool { work: Some(work), next: 0, parts };
    local_apic::wake_others();
    help();
    while DONE.load(Acquire) < parts {
        spin_loop();
    }
    POOL.lock().work = None;
}

fn parts_for(units: usize) -> (usize, usize) {
    let most = (cpu::count() * PARTS_PER_CPU).min(MOST_PARTS);
    let size = units.div_ceil(most).max(1);
    (units.div_ceil(size), size)
}

struct Pieces(*mut u8);

// SAFETY: each part uses only its own range of the memory.
unsafe impl Sync for Pieces {}

pub fn for_each_part<F: Fn(usize, &mut [u8]) + Sync>(data: &mut [u8], unit: usize, run_part: F) {
    let (parts, size) = parts_for(data.len().div_ceil(unit));
    let (len, start) = (data.len(), Pieces(data.as_mut_ptr()));
    run(parts, &|part| {
        let start = &start;
        let from = (part * size * unit).min(len);
        let to = (from + size * unit).min(len);
        // SAFETY: the ranges of two parts do not overlap, and the caller's borrow lasts until all are done.
        let data = unsafe { core::slice::from_raw_parts_mut(start.0.add(from), to - from) };
        run_part(part * size, data);
    });
}

pub fn test() {
    const NUMBERS: usize = 4_000_000;
    let sums = [const { AtomicU64::new(0) }; MOST_CPUS];
    let (parts, size) = parts_for(NUMBERS);
    run(parts, &|part| {
        let numbers = part * size..((part + 1) * size).min(NUMBERS);
        sums[cpu::this()].fetch_add(numbers.map(|number| number as u64).sum(), Relaxed);
    });
    let sums = sums.map(AtomicU64::into_inner);
    let is_right = sums.iter().sum::<u64>() == (NUMBERS as u64) * (NUMBERS as u64 - 1) / 2;
    let cores = sums.iter().filter(|&&sum| sum != 0).count();
    smp_selftest_cores.store(cores as i32, Relaxed);
    smp_selftest_ok.store(is_right.into(), Relaxed);
    log!("[smp] parallel self-test: sum(0..{NUMBERS}) {} on {cores} core(s)", if is_right { "OK" } else { "MISMATCH" });
}
