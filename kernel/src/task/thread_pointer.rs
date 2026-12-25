use core::arch::asm;
use core::sync::atomic::AtomicI32;

use super::*;
use crate::cpu::{read_register, write_register};
use crate::log;

const FS_BASE: u32 = 0xC000_0100;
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
fn test() {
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

export! {
    fn task_set_fs_base(address: u64) {
        with_current((), |task| task.fs_base = address);
        load(address);
    }
    fn task_fs_base() -> u64 { with_current(0, |task| task.fs_base) }
    fn task_fs_base_selftest() { test() }
}

export! {
    unsafe fn task_fs_base_live(address: *mut u64, cached: *mut u64, cpu: *mut c_int) {
        let _interrupts = NoInterrupts::new();
        address.write(live());
        cached.write(LOADED[cpu::this()].address.load(Relaxed));
        cpu.write(cpu::this() as c_int);
    }
    unsafe fn task_fs_base_last(task: *mut c_int, load: *mut u64, loads: *mut u64) {
        let last = &LOADED[cpu::this()];
        task.write(last.task.load(Relaxed));
        load.write(last.load.load(Relaxed));
        loads.write(LOADS.load(Relaxed));
    }
    unsafe fn task_fs_base_stamp(load: *mut u64, cpu: *mut c_int) {
        let (stamp, core) = with_current((0, NOBODY), |task| (task.fs_stamp, task.fs_core));
        load.write(stamp);
        cpu.write(core);
    }
    unsafe fn task_copy_tls(to: *mut Task, from: *mut Task) {
        (*to).fs_base = (*from).fs_base;
        (*to).robust = (*from).robust;
    }
}
