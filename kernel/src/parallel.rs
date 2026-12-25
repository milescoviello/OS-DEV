use core::ffi::{c_int, c_void};

use crate::bindings::smp_parallel_for;

struct Work<'a, F> {
    data: *mut u8,
    len: usize,
    unit: usize,
    run: &'a F,
}

unsafe extern "C" fn part<F: Fn(usize, &mut [u8]) + Sync>(low: c_int, high: c_int, work: *mut c_void) {
    // SAFETY: `for_each_part` passes its own `Work`, which outlives the job.
    let work = unsafe { &*work.cast::<Work<F>>() };
    let (low, high) = (low as usize, high as usize);
    let (start, end) = (low * work.unit, (high * work.unit).min(work.len));
    // SAFETY: the pool hands out ranges that do not overlap, and the caller's borrow lasts until all are done.
    let data = unsafe { core::slice::from_raw_parts_mut(work.data.add(start), end - start) };
    (work.run)(low, data);
}

pub fn for_each_part<F: Fn(usize, &mut [u8]) + Sync>(data: &mut [u8], unit: usize, run: F) {
    let units = c_int::try_from(data.len().div_ceil(unit)).expect("fewer than 2^31 units");
    let mut work = Work { data: data.as_mut_ptr(), len: data.len(), unit, run: &run };
    // SAFETY: `part` matches the type of `work`, and the call returns only when every part has run.
    unsafe { smp_parallel_for(units, Some(part::<F>), (&raw mut work).cast()) }
}
