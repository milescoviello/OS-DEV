use core::hint::spin_loop;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU32, Ordering::*, fence};

use super::interrupt::{CPU_TIMER, FLUSH_MAPPINGS, RESCHEDULE, SPURIOUS, WAKE};
use super::{MOST_CPUS, count, read_register, this, write_register};
use crate::log;
use crate::memory::map_device;
use crate::timer::pit;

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

/// One interrupt is enough until the CPU takes it, however many tasks become ready meanwhile.
pub fn poke(cpu: usize) -> bool {
    if !is_on() || cpu == this() || count() <= 1 || IS_POKED[cpu].swap(true, AcqRel) {
        return false;
    }
    send(IDS[cpu].load(Relaxed), RESCHEDULE as u32 | ASSERT);
    wait_until_sent(MOST_POLLS);
    true
}

/// The CPU that goes to rest says so before it looks for work a last time, and here the work comes before the look at who
/// rests. In another order both could miss each other.
pub fn poke_an_idle_cpu() -> bool {
    fence(SeqCst);
    (0..MOST_CPUS).any(|cpu| IS_IDLE[cpu].load(Relaxed) && poke(cpu))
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
        write(TIMER, CPU_TIMER as u32 | PERIODIC);
        write(TIMER_START, count);
    }
}
