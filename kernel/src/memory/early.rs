use core::cell::UnsafeCell;
use core::ops::Range;

use super::KERNEL_IMAGE;
use super::tables::{self, ADDRESS, ENTRIES, HUGE, HUGE_PAGE, PRESENT, WRITABLE};

const TABLES: usize = 2;
const TOP_SHIFT: u32 = 39;
const GIBIBYTE_SHIFT: u32 = 30;
/// The two gibibytes below the kernel's image, in the table that the boot code made for it.
const PLACE: usize = KERNEL_IMAGE - (TABLES << GIBIBYTE_SHIFT);

#[repr(C, align(4096))]
struct Entries(UnsafeCell<[u64; TABLES * ENTRIES]>);

// SAFETY: only the start of the kernel uses it, on one CPU.
unsafe impl Sync for Entries {}

static ENTRIES_FOR_IMAGE: Entries = Entries(UnsafeCell::new([0; TABLES * ENTRIES]));

fn index(address: usize, shift: u32) -> usize {
    address >> shift & (ENTRIES - 1)
}

/// The boot code maps only the first gibibyte, and the window to all of memory needs the frames that this helps to find.
///
/// # Safety
/// This CPU is the only one that runs, and the tables of the boot code are in use. Nothing writes to `range` while `read`
/// has it.
pub unsafe fn with<T>(range: &Range<u64>, read: impl FnOnce(&[u8]) -> T) -> Option<T> {
    let first = range.start & !(HUGE_PAGE - 1);
    let count = usize::try_from((range.end - first).div_ceil(HUGE_PAGE)).ok()?;
    if count > TABLES * ENTRIES {
        return None;
    }
    let low = |address: u64| core::ptr::with_exposed_provenance_mut::<u64>(KERNEL_IMAGE + (address & ADDRESS) as usize);
    let own = ENTRIES_FOR_IMAGE.0.get();
    // SAFETY: the boot code's tables and this one are in the kernel's image, which is mapped. Nobody else uses these
    // two gibibytes.
    unsafe {
        *own = core::array::from_fn(|index| {
            if index < count { (first + index as u64 * HUGE_PAGE) | PRESENT | WRITABLE | HUGE } else { 0 }
        });
        let gibibytes = low(low(tables::root()).add(index(PLACE, TOP_SHIFT)).read());
        for table in 0..TABLES {
            let address = (own.addr() - KERNEL_IMAGE + table * size_of::<[u64; ENTRIES]>()) as u64;
            gibibytes.add(index(PLACE, GIBIBYTE_SHIFT) + table).write(address | PRESENT | WRITABLE);
        }
        tables::forget_all();
        let start = PLACE + (range.start - first) as usize;
        let bytes =
            core::slice::from_raw_parts(core::ptr::with_exposed_provenance(start), (range.end - range.start) as usize);
        let result = read(bytes);
        (0..TABLES).for_each(|table| gibibytes.add(index(PLACE, GIBIBYTE_SHIFT) + table).write(0));
        tables::forget_all();
        Some(result)
    }
}
