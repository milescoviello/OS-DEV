use core::cell::UnsafeCell;
use core::hint::black_box;

use crate::log;
use crate::memory::frames::Frame;
use crate::memory::tables;

const RETURN: u8 = 0xC3;

fn go_deeper(depth: usize) -> usize {
    let mut room = [depth as u8; 512];
    black_box(&mut room);
    if black_box(true) { go_deeper(depth + 1) + usize::from(room[depth % room.len()]) } else { depth }
}

pub fn overflow_the_stack() {
    log!("[kstacktest] deliberately overflowing this task's kernel stack...");
    black_box(go_deeper(0));
}

struct Data(UnsafeCell<[u8; 16]>);

// SAFETY: only the start-up task uses it.
unsafe impl Sync for Data {}

static DATA: Data = Data(UnsafeCell::new([0; 16]));

/// # Safety
/// `RETURN` is at the address.
unsafe fn call(address: *mut u8) {
    // SAFETY: a function that only returns may be called with any arguments.
    unsafe { core::mem::transmute::<*mut u8, extern "C" fn()>(address)() };
}

pub fn run_data() {
    let start = DATA.0.get().cast::<u8>();
    log!("[wxtest] calling into a no-execute .bss buffer (W^X/NX must fault)...");
    // SAFETY: nothing else uses the data.
    unsafe {
        start.write_volatile(RETURN);
        call(start);
    }
    log!("[wxtest] FAILED: executed bytes from a no-execute data page -- W^X is NOT enforced!");
}

pub fn run_page_of_a_program() {
    const ADDRESS: u64 = 0xFFFF_9038_0000_0000;
    let page = Frame::new().map(Frame::into_address);
    let flags = tables::WRITABLE | tables::USER;
    if page.and_then(|page| tables::map(tables::root(), ADDRESS, page, flags)).is_none() {
        return log!("[smeptest] setup failed (OOM) -- skipping");
    }
    let start = core::ptr::with_exposed_provenance_mut::<u8>(ADDRESS as usize);
    log!("[smeptest] executing a ring-3 (user) page from ring 0 (SMEP must fault)...");
    // SAFETY: the page was just mapped, and nothing else uses it.
    unsafe {
        start.write_volatile(RETURN);
        call(start);
    }
    log!("[smeptest] FAILED: the kernel executed a user page -- SMEP is NOT enforced!");
}
