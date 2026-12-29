use core::hint::spin_loop;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, AtomicU64, Ordering::*, fence};

use super::interrupt::{CPU_TIMER, FLUSH_MAPPINGS, RESCHEDULE, SPURIOUS, WAKE};
use super::{MOST_CPUS, read_register, this, time_stamp, write_register};
use crate::log;
use crate::memory::map_device;
use crate::timer::{self, NS_PER_MS, pit};

const ADDRESS: u64 = 0xFEE0_0000;
const SIZE: u64 = 0x400;
const BASE_REGISTER: u32 = 0x1B;
const BASE_ENABLE: u64 = 1 << 11;

const ID: usize = 0x020;
const TASK_PRIORITY: usize = 0x080;
const END_OF_INTERRUPT: usize = 0x0B0;
const SPURIOUS_VECTOR: usize = 0x0F0;
const COMMAND: usize = 0x300;
const TARGET: usize = 0x310;
const TIMER: usize = 0x320;
const TIMER_START: usize = 0x380;
const TIMER_LEFT: usize = 0x390;
const TIMER_DIVIDER: usize = 0x3E0;

const ENABLE: u32 = 0x100;
const DIVIDE_BY_16: u32 = 0x3;
const ONCE: u32 = 0;
const PERIODIC: u32 = 1 << 17;
const TIMER_HZ: u32 = 1000;

const START_AGAIN: u32 = 0x4500;
const START_AT_PAGE: u32 = 0x4600;
const NON_MASKABLE: u32 = 2 | 4 << 8;
const ASSERT: u32 = 1 << 14;
const ALL_OTHERS: u32 = 3 << 18;
const IS_PENDING: u32 = 1 << 12;
const MOST_POLLS: u32 = 1_000_000;

static REGISTERS: AtomicPtr<u32> = AtomicPtr::new(null_mut());
static TIMER_COUNT: AtomicU32 = AtomicU32::new(0);
/// Machines leave gaps between these, such as 0 and 2 for two CPUs, so they do not number anything else.
static IDS: [AtomicU8; MOST_CPUS] = [const { AtomicU8::new(0) }; MOST_CPUS];
static IS_IDLE: [AtomicBool; MOST_CPUS] = [const { AtomicBool::new(false) }; MOST_CPUS];
static IS_POKED: [AtomicBool; MOST_CPUS] = [const { AtomicBool::new(false) }; MOST_CPUS];
static IS_SET_EARLIER: [AtomicBool; MOST_CPUS] = [const { AtomicBool::new(false) }; MOST_CPUS];
/// The first CPU has its regular ticks from another timer, so this one never has a regular tick there.
static NEXT_REGULAR: [AtomicU64; MOST_CPUS] = [const { AtomicU64::new(u64::MAX) }; MOST_CPUS];

pub fn is_on() -> bool {
    !REGISTERS.load(Relaxed).is_null()
}

fn read(register: usize) -> u32 {
    let registers = REGISTERS.load(Relaxed);
    // SAFETY: the pointer is null or maps this CPU's controller, whose registers all lie in it.
    if registers.is_null() { 0 } else { unsafe { registers.byte_add(register).read_volatile() } }
}

fn write(register: usize, value: u32) {
    let registers = REGISTERS.load(Relaxed);
    if !registers.is_null() {
        // SAFETY: as in `read`.
        unsafe { registers.byte_add(register).write_volatile(value) };
    }
}

pub fn id() -> usize {
    (read(ID) >> 24) as usize
}

pub fn acknowledge() {
    write(END_OF_INTERRUPT, 0);
}

fn wait_until_sent(polls: u32) {
    let _ = (0..polls).take_while(|_| read(COMMAND) & IS_PENDING != 0).map(|_| spin_loop()).count();
}

fn send(id: u8, command: u32) {
    write(TARGET, u32::from(id) << 24);
    write(COMMAND, command);
}

pub fn start_cpu(id: u8, page: u32, is_up: impl Fn() -> bool) -> bool {
    /// The host of a virtual machine can have much else to do.
    const TRIES: u32 = 5000;
    let send = |command| {
        send(id, command);
        wait_until_sent(u32::MAX);
    };
    send(START_AGAIN);
    pit::wait_us(10_000);
    send(START_AT_PAGE | page);
    pit::wait_us(200);
    send(START_AT_PAGE | page);
    (0..TRIES).any(|_| {
        let is_up = is_up();
        if !is_up {
            pit::wait_us(1000);
        }
        is_up
    })
}

pub fn wake_others() {
    write(COMMAND, WAKE as u32 | ASSERT | ALL_OTHERS);
    wait_until_sent(MOST_POLLS);
}

pub fn ask_to_flush(cpu: usize) {
    send(IDS[cpu].load(Relaxed), FLUSH_MAPPINGS as u32 | ASSERT);
    wait_until_sent(MOST_POLLS);
}

pub fn stop_others() {
    send(0, NON_MASKABLE | ASSERT | ALL_OTHERS);
}

pub fn park_others() {
    write(COMMAND, START_AGAIN | ALL_OTHERS);
    wait_until_sent(MOST_POLLS);
    pit::wait_us(10_000);
}

pub fn stop_timer() {
    write(TIMER_START, 0);
}

/// One interrupt is enough until the CPU takes it, however many tasks become ready meanwhile. A CPU that rests and wakes
/// a task itself, in an interrupt, looks for work after that anyway.
pub fn poke(cpu: usize) -> bool {
    if !is_on() || IS_POKED[cpu].swap(true, AcqRel) {
        return false;
    }
    if cpu != this() || !IS_IDLE[cpu].load(Relaxed) {
        send(IDS[cpu].load(Relaxed), RESCHEDULE as u32 | ASSERT);
        wait_until_sent(MOST_POLLS);
    }
    true
}

/// The CPU that goes to rest says so before it looks for work a last time, and here the work comes before the look at who
/// rests. In another order both could miss each other.
pub fn poke_an_idle_cpu(can_help: impl Fn(usize) -> bool) -> bool {
    fence(SeqCst);
    let first = this();
    let others = (0..MOST_CPUS).filter(|&cpu| cpu != first);
    let mut nearest_first = core::iter::once(first).chain(others);
    nearest_first.any(|cpu| IS_IDLE[cpu].load(Relaxed) && can_help(cpu) && poke(cpu))
}

pub fn is_awake() {
    IS_POKED[this()].store(false, Release);
}

pub fn set_idle(is_idle: bool) {
    IS_IDLE[this()].store(is_idle, SeqCst);
}

/// An interrupt that ends the rest of a CPU goes straight on to a task, so the one that rested cannot say so itself.
pub fn has_task() {
    if IS_IDLE[this()].load(Relaxed) {
        set_idle(false);
        is_awake();
    }
}

#[cfg(test)]
pub fn is_idle(cpu: usize) -> bool {
    IS_IDLE[cpu].load(Relaxed)
}

pub fn turn_on() {
    // SAFETY: turns on this CPU's own interrupt controller, whose vectors are filled in.
    unsafe { write_register(BASE_REGISTER, read_register(BASE_REGISTER) | BASE_ENABLE) };
    IDS[this()].store(id() as u8, Relaxed);
    write(TASK_PRIORITY, 0);
    write(SPURIOUS_VECTOR, ENABLE | SPURIOUS as u32);
}

pub fn find() {
    // SAFETY: every x86-64 CPU has its controller at this address.
    REGISTERS.store(unsafe { map_device(ADDRESS..ADDRESS + SIZE) }, Release);
    turn_on();
}

pub fn calibrate_timer() {
    const MEASURED_MS: u32 = 10;
    write(TIMER_DIVIDER, DIVIDE_BY_16);
    write(TIMER_START, u32::MAX);
    pit::wait_us(MEASURED_MS * 1000);
    let left = read(TIMER_LEFT);
    write(TIMER_START, 0);
    let per_ms = (u32::MAX - left) / MEASURED_MS;
    TIMER_COUNT.store(per_ms, Relaxed);
    log!(
        "[smp] LAPIC timer calibrated: {per_ms} ticks/ms, initial-count={per_ms} for {TIMER_HZ} Hz (sleeper scan; \
         accounting still {} Hz)",
        crate::timer::HZ
    );
}

pub fn start_timer() {
    let count = TIMER_COUNT.load(Relaxed);
    if count != 0 {
        write(TIMER_DIVIDER, DIVIDE_BY_16);
        set_timer(PERIODIC, count);
        NEXT_REGULAR[this()].store(time_stamp() + timer::cycles_per_ms(), Relaxed);
    }
}

pub fn start_timer_without_ticks() {
    write(TIMER_DIVIDER, DIVIDE_BY_16);
}

fn set_timer(mode: u32, count: u32) {
    write(TIMER, CPU_TIMER as u32 | mode);
    write(TIMER_START, count);
}

/// KVM makes the period of a periodic timer 0.2 ms at least, so this one rings only once.
fn ring_once_after(cycles: u64) {
    let per_ms = u64::from(TIMER_COUNT.load(Relaxed));
    set_timer(ONCE, (cycles * per_ms / timer::cycles_per_ms().max(1)).max(1) as u32);
}

/// A regular tick that comes first is as good.
pub fn ring_in(ns: u64) -> bool {
    const SHORTEST: u64 = NS_PER_MS / 1000;
    const LONGEST: u64 = 100 * NS_PER_MS;
    let (cpu, cycles) = (this(), ns.clamp(SHORTEST, LONGEST) * timer::cycles_per_ms() / NS_PER_MS);
    if TIMER_COUNT.load(Relaxed) == 0 || cycles == 0 || time_stamp() + cycles >= NEXT_REGULAR[cpu].load(Relaxed) {
        return false;
    }
    IS_SET_EARLIER[cpu].store(true, Relaxed);
    ring_once_after(cycles);
    true
}

/// What was left of the period of the regular ticks has to be set after a ring.
pub fn rings_as_usual() -> bool {
    const NOT_WORTH_A_RING: u64 = 16;
    let (cpu, now, period) = (this(), time_stamp(), timer::cycles_per_ms());
    let next = NEXT_REGULAR[cpu].load(Relaxed);
    if next == u64::MAX {
        return false;
    }
    if IS_SET_EARLIER[cpu].load(Relaxed) {
        let left = next.saturating_sub(now);
        if left > period / NOT_WORTH_A_RING {
            ring_once_after(left);
            return false;
        }
        IS_SET_EARLIER[cpu].store(false, Relaxed);
        set_timer(PERIODIC, TIMER_COUNT.load(Relaxed));
    }
    NEXT_REGULAR[cpu].store(now + period, Relaxed);
    true
}
