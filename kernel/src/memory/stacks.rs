use core::ffi::c_void;
use core::ops::Range;
use core::ptr::null_mut;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use capi::export;

use super::PAGE;
use super::frames::{self, Frame};
use super::tables::{NO_EXECUTE, WRITABLE, map, root, translate, unmap};
use crate::log;

const WINDOW: Range<u64> = 0xFFFF_9040_0000_0000..0xFFFF_9080_0000_0000;
const TEST_SIZE: u64 = 16384;

/// Addresses are never used twice, so a stack that is used after its task ended faults instead of changing another's.
static NEXT: AtomicU64 = AtomicU64::new(WINDOW.start);

fn pages(start: u64, size: u64) -> impl Iterator<Item = u64> {
    (start..start + size.next_multiple_of(PAGE)).step_by(PAGE as usize)
}

pub fn free(start: u64, size: u64) {
    for page in pages(start, size) {
        let frame = translate(root(), page);
        unmap(page);
        if let Some(frame) = frame {
            frames::release(frame);
        }
    }
}

pub fn new(size: u64) -> Option<u64> {
    if size == 0 {
        return None;
    }
    let guarded = size.next_multiple_of(PAGE) + 2 * PAGE;
    let guard = NEXT.fetch_add(guarded, Relaxed);
    if guard + guarded > WINDOW.end {
        return None;
    }
    let start = guard + PAGE;
    for page in pages(start, size) {
        let frame = Frame::new();
        let is_mapped = frame.and_then(|frame| {
            map(root(), page, frame.address(), WRITABLE | NO_EXECUTE)?;
            frame.into_address();
            Some(())
        });
        if is_mapped.is_none() {
            free(start, page - start);
            return None;
        }
    }
    Some(start)
}

pub fn is_in_window(address: u64) -> bool {
    WINDOW.contains(&address)
}

fn test() {
    let Some(start) = new(TEST_SIZE) else {
        return log!("[ !! ] guarded kernel stacks: self-test alloc failed");
    };
    let is_mapped = |address| translate(root(), address).is_some();
    let usable = is_mapped(start) && is_mapped(start + TEST_SIZE - PAGE);
    let (low, high) = (!is_mapped(start - PAGE), !is_mapped(start + TEST_SIZE));
    free(start, TEST_SIZE);
    log!(
        "[ {} ] guarded kernel task stacks: usable mapped={}, guard pages unmapped lo={} hi={}",
        if usable && low && high { "ok" } else { "!!" },
        u8::from(usable),
        u8::from(low),
        u8::from(high)
    );
}

export! {
    fn kstack_alloc(size: u64) -> *mut c_void {
        new(size).map_or(null_mut(), |start| core::ptr::with_exposed_provenance_mut(start as usize))
    }
    fn kstack_free(start: *mut c_void, size: u64) {
        if !start.is_null() {
            free(start.addr() as u64, size);
        }
    }
    fn kstack_selftest() { test() }
}
