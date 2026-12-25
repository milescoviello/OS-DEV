use core::ffi::c_int;

use capi::export;

use crate::bindings::app_fault_handle;
use crate::memory::PAGE;
use crate::memory::tables::{COPY_ON_WRITE, UserPage, WRITABLE, user_page};

const WRITE_TO_PRESENT_PAGE: u64 = 0x7;

/// Pages appear when a program first touches them, and a shared page is copied before anything is written to it.
fn is_ready(page: u64) -> bool {
    // SAFETY: does what the running program's own access to the page would do.
    let fault = |error| unsafe { app_fault_handle(page, error) } != 0;
    match user_page(page) {
        UserPage::Missing => fault(0) && matches!(user_page(page), UserPage::Mapped(_)),
        UserPage::Forbidden => false,
        UserPage::Mapped(entry) => {
            entry & (COPY_ON_WRITE | WRITABLE) != COPY_ON_WRITE
                || !fault(WRITE_TO_PRESENT_PAGE)
                || matches!(user_page(page), UserPage::Mapped(_))
        }
    }
}

pub fn is_range_ready(start: u64, len: u64) -> bool {
    let Some(last) = start.checked_add(len) else { return false };
    len == 0 || (start & !(PAGE - 1)..last).step_by(PAGE as usize).all(is_ready)
}

/// Copies, so that the program cannot change the bytes between their check and their use.
pub fn read(address: u64, out: &mut [u8]) -> bool {
    let is_readable = is_range_ready(address, out.len() as u64);
    if is_readable {
        let from = core::ptr::with_exposed_provenance::<u8>(address as usize);
        // SAFETY: the program may read this range, so it is mapped, and `out` is kernel memory.
        unsafe { from.copy_to_nonoverlapping(out.as_mut_ptr(), out.len()) };
    }
    is_readable
}

pub fn write(address: u64, bytes: &[u8]) -> bool {
    let is_writable = is_range_ready(address, bytes.len() as u64);
    if is_writable {
        let to = core::ptr::with_exposed_provenance_mut::<u8>(address as usize);
        // SAFETY: the program may use this range, so it is mapped, and `bytes` is kernel memory.
        unsafe { to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    }
    is_writable
}

pub fn has_end(start: u64, most: u64) -> bool {
    let mut at = start;
    let end = start.saturating_add(most);
    while at < end {
        let next_page = (at & !(PAGE - 1)).saturating_add(PAGE);
        if !is_ready(at & !(PAGE - 1)) {
            return false;
        }
        // SAFETY: the page is mapped for the program.
        let is_end = |at: u64| unsafe { core::ptr::with_exposed_provenance::<u8>(at as usize).read_volatile() } == 0;
        if (at..next_page.min(end)).any(is_end) {
            return true;
        }
        at = next_page;
    }
    false
}

export! {
    fn vmm_user_ok(start: u64, len: u64) -> c_int { is_range_ready(start, len).into() }
    fn vmm_user_str_ok(start: u64, most: u64) -> c_int { has_end(start, most).into() }
}
