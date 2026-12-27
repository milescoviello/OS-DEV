use alloc::alloc::{alloc, dealloc};
use core::alloc::Layout;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicUsize};

use super::*;
use crate::cpu::fpu;
use crate::log;

const ALIGN: usize = 64;
const SMALLEST: usize = 512;
const CONTROL: usize = 24;
const CONTROL_MASK: usize = 28;
const DEFAULT_CONTROL_MASK: u32 = 0xFFBF;
const HEADER: usize = 512;
const HEADER_WORDS: usize = 8;
const X87_AND_SSE: u64 = 3;
const AVX_512: u64 = 0xE0;

static IS_WHOLE: AtomicBool = AtomicBool::new(false);
static SIZE: AtomicUsize = AtomicUsize::new(SMALLEST);

/// FXSAVE leaves out the upper halves of the AVX registers, so a CPU with AVX needs XSAVE.
pub fn use_whole() {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    if !fpu::turn_on_xsave() {
        if !IS_REPORTED.swap(true, Relaxed) {
            log!("[ .. ] fpu: no XSAVE/AVX on this CPU -- staying on FXSAVE (AVX binaries will #UD)");
        }
        return;
    }
    if !IS_WHOLE.load(Relaxed) {
        let (size, state) = (fpu::state_size().max(SMALLEST), fpu::enabled_state());
        fpu::save_empty_whole();
        SIZE.store(size, Relaxed);
        IS_WHOLE.store(true, Release);
        let avx_512 = if state & AVX_512 == AVX_512 { " -- incl. AVX-512" } else { "" };
        log!("[ ok ] fpu: XSAVE enabled, XCR0={state:x} (state area {size} bytes){avx_512}");
    }
}

pub fn is_whole() -> bool {
    IS_WHOLE.load(Acquire)
}

fn empty() -> *const u8 {
    if is_whole() { fpu::empty_whole() } else { fpu::empty_small() }
}

/// The heap aligns to 16 bytes and XSAVE needs 64.
fn aligned(block: *mut u8) -> *mut c_void {
    block.map_addr(|start| start.next_multiple_of(ALIGN)).cast()
}

fn area(task: &Task) -> Option<*mut c_void> {
    (!task.fxbuf.is_null()).then(|| aligned(task.fxbuf))
}

/// The size is known before the first task is made and stays the same after that.
fn block_layout() -> Layout {
    Layout::array::<u8>(SIZE.load(Relaxed) + ALIGN).expect("a few kilobytes")
}

pub fn new() -> *mut u8 {
    // SAFETY: the size is not zero.
    let block = unsafe { alloc(block_layout()) };
    if !block.is_null() {
        // SAFETY: the block has room for the state behind the aligned start.
        unsafe { aligned(block).cast::<u8>().copy_from_nonoverlapping(empty(), SIZE.load(Relaxed)) };
    }
    block
}

/// # Safety
/// `block` is null or came from `new`, and nobody uses it any more.
pub unsafe fn free(block: *mut u8) {
    if !block.is_null() {
        // SAFETY: passed on to the caller.
        unsafe { dealloc(block, block_layout()) };
    }
}

pub fn save(task: &Task) {
    if let Some(area) = area(task) {
        // SAFETY: the area is aligned and large enough for the instruction that is used.
        unsafe { if is_whole() { fpu::save(area) } else { fpu::save_small(area) } };
    }
}

pub fn load(task: &Task) {
    if let Some(area) = area(task) {
        // SAFETY: the area holds what `save` wrote, or a copy of the empty state.
        unsafe { if is_whole() { fpu::restore(area) } else { fpu::restore_small(area) } };
    }
}

/// The CPU faults when it loads control bits or header words that it does not know, and `state` comes from a program.
fn install(task: &Task, state: Option<&[u8]>, is_small: bool) {
    put(task, state, is_small);
    load(task);
}

fn put(task: &Task, state: Option<&[u8]>, is_small: bool) {
    let Some(area) = area(task) else { return };
    let size = SIZE.load(Relaxed);
    let _interrupts = NoInterrupts::new();
    // SAFETY: the area belongs to the running task and has `size` bytes, like the empty state.
    let (area, empty) = unsafe {
        (core::slice::from_raw_parts_mut(area.cast::<u8>(), size), core::slice::from_raw_parts(empty(), size))
    };
    area.copy_from_slice(empty);
    if let Some(state) = state {
        let len = state.len().min(size);
        area[..len].copy_from_slice(&state[..len]);
        let word = |from: &[u8], at: usize| from[at..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes));
        let mask = Some(word(empty, CONTROL_MASK)).filter(|&mask| mask != 0).unwrap_or(DEFAULT_CONTROL_MASK);
        let control = word(area, CONTROL) & mask;
        area[CONTROL..][..4].copy_from_slice(&control.to_le_bytes());
        if is_whole() {
            let (used, rest) = area[HEADER..][..HEADER_WORDS * 8].split_at_mut(8);
            let wanted = used.first_chunk().map_or(0, |bytes| u64::from_le_bytes(*bytes));
            let allowed = if is_small { X87_AND_SSE } else { u64::MAX };
            used.copy_from_slice(&(wanted & fpu::enabled_state() & allowed).to_le_bytes());
            rest.fill(0);
        }
    }
}

/// `task` is off its CPU, so all of its state is in memory.
pub fn of_stopped(task: &Task) -> Option<&[u8]> {
    // SAFETY: the task owns the area, which has this size.
    area(task).map(|area| unsafe { core::slice::from_raw_parts(area.cast(), size()) })
}

/// As for `of_stopped`. The task loads it when it runs again.
pub fn change_stopped(task: &Task, state: &[u8]) {
    put(task, Some(state), state.len() <= SMALLEST);
}

pub fn size() -> usize {
    SIZE.load(Relaxed)
}

pub fn snapshot() -> Option<&'static [u8]> {
    with_current(None, |task| {
        save(task);
        // SAFETY: the task owns the area as long as it runs, and it has this size.
        area(task).map(|area| unsafe { core::slice::from_raw_parts(area.cast(), size()) })
    })
}

pub fn install_own(state: Option<&[u8]>, is_small: bool) {
    with_current((), |task| install(task, state, is_small));
}

/// `to` does not run yet.
pub fn copy_own(to: &mut Task) {
    if let (Some(state), Some(to)) = (snapshot(), area(to)) {
        // SAFETY: both areas have this size, and are not the same.
        unsafe { to.cast::<u8>().copy_from_nonoverlapping(state.as_ptr(), state.len()) };
    }
}
