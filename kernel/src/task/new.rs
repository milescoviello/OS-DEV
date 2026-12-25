use alloc::alloc::{alloc_zeroed, dealloc};
use core::alloc::Layout;
use core::arch::naked_asm;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicI32};

use super::queue::{QUEUE, insert_after};
use super::switch::{KERNEL_ROOT, STACK_MARK, exit, finish};
use super::*;
use crate::cpu::start;
use crate::memory::{heap, stacks};

const STACK_SIZE: u64 = 16 * 1024;
const ANY_CPU: c_int = -1;

pub type Entry = unsafe extern "C" fn(*mut c_void);

static NEXT_ID: AtomicI32 = AtomicI32::new(0);
static IS_READY: AtomicBool = AtomicBool::new(false);

/// `change_stack` pops the entry and its argument into these registers when the task first runs.
#[unsafe(naked)]
unsafe extern "C" fn first_run() {
    naked_asm!("mov rdi, r12", "mov rsi, r13", "call {}", sym begin)
}

unsafe extern "C" fn begin(entry: Entry, argument: *mut c_void) -> ! {
    finish();
    crate::cpu::enable_interrupts();
    // SAFETY: whoever made the task passed an entry that takes this argument.
    unsafe { entry(argument) };
    exit()
}

fn new_task() -> Option<&'static mut Task> {
    // SAFETY: a task of zeros is valid, and its size is not zero.
    let task = unsafe { alloc_zeroed(Layout::new::<Task>()).cast::<Task>().as_mut() }?;
    task.id = NEXT_ID.fetch_add(1, Relaxed);
    task.weight = NORMAL_WEIGHT;
    task.affinity = u32::MAX;
    task.pin_core = ANY_CPU;
    task.vruntime = QUEUE.lock().least_runtime();
    task.fxbuf = float_state::new();
    if task.fxbuf.is_null() {
        // SAFETY: nobody else knows about the task.
        unsafe { free(task) };
        return None;
    }
    Some(task)
}

#[cfg(test)]
fn give_stack(_: &mut Task, _: u64, _: Entry, _: *mut c_void) -> Option<()> {
    Some(())
}

#[cfg(not(test))]
fn give_stack(task: &mut Task, size: u64, entry: Entry, argument: *mut c_void) -> Option<()> {
    let start = stacks::new(size)?;
    let top = (start + size) & !15;
    let start_of_stack = core::ptr::with_exposed_provenance_mut::<u64>(start as usize);
    let first = first_run as unsafe extern "C" fn() as usize as u64;
    let registers = [0, 0, argument.expose_provenance() as u64, entry as usize as u64, 0, 0, first];
    task.rsp = top - size_of_val(&registers) as u64;
    // SAFETY: the stack is mapped and nobody uses it yet.
    unsafe {
        start_of_stack.write(STACK_MARK);
        core::ptr::with_exposed_provenance_mut::<[u64; 7]>(task.rsp as usize).write(registers);
    }
    task.stack_base = start;
    task.kstack_top = top;
    Some(())
}

/// # Safety
/// `task` is allocated, off every CPU and off the ring, and nobody uses it any more.
pub unsafe fn free(task: *mut Task) {
    crate::ipc::forget(task);
    crate::net::forget(task);
    crate::user_files::forget(task);
    // SAFETY: passed on to the caller. Each part came from the allocator that takes it back.
    unsafe {
        if (*task).stack_base != 0 {
            stacks::free((*task).stack_base, (*task).kstack_top - (*task).stack_base);
        }
        float_state::free((*task).fxbuf);
        heap::free((*task).sig_saved);
        dealloc(task.cast(), Layout::new::<Task>());
    }
}

pub struct Plan {
    pub root: u64,
    pub program: *mut c_void,
    pub stack_size: u64,
    pub starts_stopped: bool,
    pub affinity: u32,
}

impl Plan {
    pub const KERNEL: Self =
        Self { root: 0, program: null_mut(), stack_size: STACK_SIZE, starts_stopped: false, affinity: u32::MAX };
}

/// # Safety
/// `entry` accepts `argument`.
pub unsafe fn create(entry: Entry, argument: *mut c_void, plan: Plan) -> *mut Task {
    let Some(task) = new_task() else { return null_mut() };
    task.state = if plan.starts_stopped { STOPPED } else { READY };
    task.cr3 = plan.root;
    task.proc_ = plan.program;
    task.affinity = plan.affinity;
    if give_stack(task, plan.stack_size, entry, argument).is_none() {
        // SAFETY: nobody else knows about the task.
        unsafe { free(task) };
        return null_mut();
    }
    let _queue = QUEUE.lock();
    // SAFETY: the running task is on the ring, and the new one is not.
    unsafe { insert_after(current(), task) };
    task
}

unsafe extern "C" fn idle(_: *mut c_void) {
    loop {
        start::idle();
    }
}

fn own_task(root: u64) -> &'static mut Task {
    let task = new_task().expect("memory for a CPU's first task");
    task.state = RUNNING;
    task.cr3 = root;
    task.last_in = timer::ms();
    task.pin_core = cpu::this() as c_int;
    task
}

fn idle_task(root: u64) -> &'static mut Task {
    let task = new_task().expect("memory for a CPU's idle task");
    task.state = READY;
    task.cr3 = root;
    task.pin_core = cpu::this() as c_int;
    task.is_floor = 1;
    give_stack(task, STACK_SIZE, idle, null_mut()).expect("memory for a CPU's idle stack");
    task
}

fn take_cpu(own: *mut Task, idle: *mut Task, root: u64) {
    let here = this_cpu();
    here.root.store(root, Relaxed);
    here.current.store(own, Release);
    here.idle.store(idle, Release);
}

pub fn adopt_first_cpu(root: u64) {
    KERNEL_ROOT.store(root, Relaxed);
    let own = own_task(root);
    own.next = own;
    let own: *mut Task = own;
    let idle = idle_task(root);
    // SAFETY: the ring holds only the first task, and no other CPU runs yet.
    unsafe { insert_after(own, idle) };
    take_cpu(own, idle, root);
    IS_READY.store(true, Release);
}

/// The code that starts a CPU becomes its first task.
pub fn adopt_this_cpu(root: u64) {
    while !IS_READY.load(Acquire) {
        core::hint::spin_loop();
    }
    let (own, idle) = (own_task(root), idle_task(root));
    {
        let _queue = QUEUE.lock();
        let first = CPUS[0].current.load(Relaxed);
        // SAFETY: the first CPU's task is on the ring, and these two are not.
        unsafe {
            insert_after(first, own);
            insert_after(own, idle);
        }
    }
    take_cpu(own, idle, root);
}

type CEntry = Option<unsafe extern "C" fn()>;

unsafe fn create_for_c(entry: CEntry, root: u64, program: *mut c_void, size: c_int, starts_stopped: bool) -> *mut Task {
    let (Some(entry), Ok(stack_size)) = (entry, u64::try_from(size)) else { return null_mut() };
    // SAFETY: a function without parameters ignores the argument register.
    unsafe {
        let entry = core::mem::transmute::<unsafe extern "C" fn(), Entry>(entry);
        create(entry, null_mut(), Plan { root, program, stack_size, starts_stopped, ..Plan::KERNEL })
    }
}

pub fn count_made() -> u64 {
    NEXT_ID.load(Relaxed) as u64
}

export! {
    unsafe fn task_create(entry: CEntry, root: u64, program: *mut c_void) -> *mut Task {
        create_for_c(entry, root, program, STACK_SIZE as c_int, false)
    }
    unsafe fn task_create_stack(entry: CEntry, root: u64, program: *mut c_void, size: c_int) -> *mut Task {
        create_for_c(entry, root, program, size, false)
    }
    unsafe fn task_create_stack_suspended(entry: CEntry, root: u64, program: *mut c_void, size: c_int) -> *mut Task {
        create_for_c(entry, root, program, size, true)
    }
    unsafe fn task_free(task: *mut Task) {
        if !task.is_null() {
            free(task);
        }
    }
}
