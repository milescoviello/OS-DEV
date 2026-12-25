use core::ffi::{CStr, c_char, c_int};

use capi::export;

use crate::lock::Lock;

#[derive(Clone, Copy)]
pub enum Refusal {
    StartsPastTheEnd,
    Overflows,
    EndsPastTheEnd,
    DriverFailed,
    BadRequest,
}

impl Refusal {
    fn reason(self) -> &'static CStr {
        match self {
            Self::StartsPastTheEnd => c"the starting LBA is at or past the device's reported capacity",
            Self::Overflows => c"lba + count overflowed 64 bits",
            Self::EndsPastTheEnd => c"the request runs past the device's reported capacity",
            Self::DriverFailed => c"the DRIVER returned an error",
            Self::BadRequest => c"the device index was out of range, or nothing was asked for",
        }
    }
}

struct Last {
    why: Option<Refusal>,
    index: c_int,
    first: u64,
    count: u64,
    sectors: u64,
}

static LAST: Lock<Last> = Lock::new(Last { why: None, index: -1, first: 0, count: 0, sectors: 0 });

pub fn refuse(why: Refusal, index: c_int, first: u64, count: u64, sectors: u64) {
    *LAST.lock() = Last { why: Some(why), index, first, count, sectors };
}

export! {
    fn blockdev_fail_why() -> *const c_char {
        LAST.lock().why.map_or(c"no recorded reason", Refusal::reason).as_ptr()
    }
}

export! {
    unsafe fn blockdev_fail_operands(index: *mut c_int, first: *mut u64, count: *mut u32, sectors: *mut u64) {
        let last = LAST.lock();
        index.write(last.index);
        first.write(last.first);
        count.write(last.count as u32);
        sectors.write(last.sectors);
    }
}
