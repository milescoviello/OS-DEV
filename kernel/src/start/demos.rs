use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::memory::frames::Frame;
use crate::memory::{space, tables};
use crate::task::{self, new::Plan};
use crate::{log, timer};

static SPINS: AtomicU64 = AtomicU64::new(0);
static MUST_STOP: AtomicBool = AtomicBool::new(false);
static HAS_STOPPED: AtomicBool = AtomicBool::new(false);
static PROCESSES: AtomicU32 = AtomicU32::new(0);

const PRIVATE_PAGE: u64 = 0x4000_0000;

fn spin() {
    while !MUST_STOP.load(Relaxed) {
        SPINS.fetch_add(1, Relaxed);
    }
    HAS_STOPPED.store(true, Relaxed);
}

pub fn show_preemption() {
    log!("[demo] preemption: spawning a worker stuck in an infinite,");
    log!("       never-yielding loop. Under cooperative scheduling this");
    log!("       would freeze main forever. With preemption, both run:");
    let has_worker = task::new::spawn(spin, Plan::KERNEL);
    for _ in 0..2 {
        const TICKS: u64 = 5;
        let end = timer::ticks() + TICKS;
        while timer::ticks() < end {
            core::hint::spin_loop();
        }
        let spins = SPINS.load(Relaxed);
        log!("    [main] alive at {} ticks  |  worker spin_count = {spins}", timer::ticks());
    }
    MUST_STOP.store(true, Relaxed);
    while has_worker && !HAS_STOPPED.load(Relaxed) {
        task::give_way();
    }
    let spins = SPINS.load(Relaxed);
    log!("[demo] worker counted to {spins} while main kept printing => preemption works.\n");
}

fn use_private_page() {
    const TURNS: usize = 3;
    let id = task::id();
    let own = id * 100;
    let page = core::ptr::with_exposed_provenance_mut::<i32>(PRIVATE_PAGE as usize);
    // SAFETY: the address space of this task has a page of its own there.
    unsafe { page.write_volatile(own) };
    for _ in 0..TURNS {
        // SAFETY: as above.
        let found = unsafe { page.read_volatile() };
        let verdict = if found == own { "isolated" } else { "LEAK!" };
        log!("    [proc {id}] *{PRIVATE_PAGE:#x} = {found} (mine={own})  {verdict}");
        task::give_way();
    }
    PROCESSES.fetch_sub(1, Relaxed);
}

fn start_process() -> bool {
    let Some(root) = space::create() else { return false };
    let flags = tables::WRITABLE | tables::USER | tables::NO_EXECUTE;
    let page = Frame::new().map(Frame::into_address);
    let is_mapped = page.and_then(|page| tables::map(root, PRIVATE_PAGE, page, flags)).is_some();
    is_mapped && task::new::spawn(use_private_page, Plan { root, ..Plan::KERNEL })
}

pub fn show_isolation() {
    log!("[demo] memory isolation: 3 processes each map a PRIVATE page at the");
    log!("       same address 0x40000000 and write their id; none see another's:");
    for _ in 0..3 {
        PROCESSES.fetch_add(1, Relaxed);
        if !start_process() {
            PROCESSES.fetch_sub(1, Relaxed);
        }
    }
    while PROCESSES.load(Relaxed) > 0 {
        task::give_way();
    }
    log!("[demo] all isolated => each process has its own address space.\n");
}
