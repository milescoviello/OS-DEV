use core::arch::asm;
use core::sync::atomic::AtomicI32;

use super::*;
use crate::cpu::{read_register, write_register};
use crate::log;

const FS_BASE: u32 = 0xC000_0100;
const GS_BASE: u32 = 0xC000_0101;
const END_OF_PROGRAMS: u64 = 1 << 47;
const NOBODY: c_int = -1;

/// Kept for the report of a fault, which has to say who loaded a wrong thread pointer.
struct Loaded {
    address: AtomicU64,
    task: AtomicI32,
    load: AtomicU64,
}

static LOADED: [Loaded; MOST_CPUS] =
    [const { Loaded { address: AtomicU64::new(0), task: AtomicI32::new(0), load: AtomicU64::new(0) } }; MOST_CPUS];
static LOADS: AtomicU64 = AtomicU64::new(0);
static SECOND: [AtomicU64; MOST_CPUS] = [const { AtomicU64::new(0) }; MOST_CPUS];

pub fn load(address: u64) {
    let _interrupts = NoInterrupts::new();
    // SAFETY: only programs use this register. The kernel is built without thread-local storage.
    unsafe { write_register(FS_BASE, address) };
    let cpu = cpu::this();
    let load = LOADS.fetch_add(1, Relaxed) + 1;
    let task = with_current(NOBODY, |task| {
        task.fs_stamp = load;
        task.fs_core = cpu as c_int;
        task.id
    });
    let loaded = &LOADED[cpu];
    loaded.address.store(address, Relaxed);
    loaded.task.store(task, Relaxed);
    loaded.load.store(load, Relaxed);
}

/// A program can clear the register behind the back of the kernel, so only two zeros in a row save the load.
pub fn load_second(address: u64) {
    let _interrupts = NoInterrupts::new();
    let before = SECOND[cpu::this()].swap(address, Relaxed);
    if address | before != 0 {
        // SAFETY: only programs use this register.
        unsafe { write_register(GS_BASE, address) };
    }
}

fn live() -> u64 {
    // SAFETY: only reads the register.
    unsafe { read_register(FS_BASE) }
}

pub static REPAIRS: AtomicU64 = AtomicU64::new(0);

/// A thread that runs with a wrong thread pointer reads the variables of another one. Where the register is lost is
/// not known, so every page fault looks for it.
pub fn repair() -> bool {
    const MOST_REPORTS: u64 = 8;
    let saved = with_current(0, |task| task.fs_base);
    let found = live();
    if saved == 0 || found == saved {
        return false;
    }
    load(saved);
    if REPAIRS.fetch_add(1, Relaxed) < MOST_REPORTS {
        log!("[fault] tid {} ran with the thread pointer {found:#x} instead of {saved:#x}", id());
    }
    true
}

/// Loading a selector clears the register behind the back of the kernel. A copy of what was loaded last would not notice.
pub fn test() {
    const ADDRESS: u64 = 0x7000_1122_3000;
    const KERNEL_DATA: u16 = 0x10;
    let _interrupts = NoInterrupts::new();
    let before = live();
    load(ADDRESS);
    // SAFETY: the kernel does not use this segment, and the register is loaded again below.
    unsafe { asm!("mov fs, {0:x}", in(reg) KERNEL_DATA, options(nostack, preserves_flags)) };
    let cleared = live();
    load(ADDRESS);
    let result = if cleared == 0 && live() == ADDRESS { "ok" } else { "FAIL" };
    load(before);
    log!("[ {result} ] tasks: a thread pointer is loaded again after a selector cleared it");
}

pub fn saved() -> u64 {
    with_current(0, |task| task.fs_base)
}

/// Loading an address that has a hole in its upper bits stops the kernel.
pub fn is_allowed(address: u64) -> bool {
    address < END_OF_PROGRAMS
}

pub fn change(address: u64) -> Option<()> {
    is_allowed(address).then_some(())?;
    with_current((), |task| task.fs_base = address);
    load(address);
    Some(())
}

pub fn saved_second() -> u64 {
    with_current(0, |task| task.gs_base)
}

pub fn change_second(address: u64) -> Option<()> {
    is_allowed(address).then_some(())?;
    with_current((), |task| task.gs_base = address);
    load_second(address);
    Some(())
}

pub struct Facts {
    pub cpu: usize,
    pub live: u64,
    pub cached: u64,
    pub writer: c_int,
    pub write: u64,
    pub writes: u64,
}

pub fn facts() -> Facts {
    let _interrupts = NoInterrupts::new();
    let cpu = cpu::this();
    let last = &LOADED[cpu];
    Facts {
        cpu,
        live: live(),
        cached: last.address.load(Relaxed),
        writer: last.task.load(Relaxed),
        write: last.load.load(Relaxed),
        writes: LOADS.load(Relaxed),
    }
}
