use core::ffi::{CStr, c_char, c_int};
use core::sync::atomic::{AtomicI32, AtomicU64, Ordering::Relaxed};

use capi::export;

use crate::lock::Lock;
use crate::text::Hex;
use crate::{log, task};

const LOW_SECTORS: u64 = 32;
const MOST_REPORTS: u64 = 32;

#[derive(Clone, Copy)]
pub enum Refusal {
    StartsPastTheEnd = 4,
    Overflows = 5,
    EndsPastTheEnd = 6,
    DriverFailed = 7,
    BadRequest = 8,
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

#[unsafe(export_name = "g_bd_fail_n")]
static REFUSED: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
#[unsafe(export_name = "g_bd_fail_cap4")]
static SECTORS_OF_LAST_PAST_THE_END: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_fail_lba4")]
static LAST_PAST_THE_END: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_badidx")]
static LAST_BAD_INDEX: AtomicI32 = AtomicI32::new(-99);
#[unsafe(export_name = "g_bd_badndev")]
static DEVICES_AT_BAD_INDEX: AtomicI32 = AtomicI32::new(-99);
#[unsafe(export_name = "g_bd_init_calls")]
pub static SEARCHES: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_reg_skipped")]
pub static REGISTERED_AGAIN: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_wr_total")]
static WRITES: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_wr_refused")]
static WRITES_REFUSED: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_wr_ref_lba")]
static LAST_WRITE_REFUSED: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_bd_wtrip_n")]
static LOW_WRITES: AtomicU64 = AtomicU64::new(0);

pub fn refuse(why: Refusal, index: c_int, first: u64, count: u64, sectors: u64) {
    REFUSED[why as usize].fetch_add(1, Relaxed);
    match why {
        Refusal::StartsPastTheEnd => {
            SECTORS_OF_LAST_PAST_THE_END.store(sectors, Relaxed);
            LAST_PAST_THE_END.store(first, Relaxed);
        }
        Refusal::BadRequest => {
            LAST_BAD_INDEX.store(index, Relaxed);
            DEVICES_AT_BAD_INDEX.store(sectors as i32, Relaxed);
        }
        _ => {}
    }
    *LAST.lock() = Last { why: Some(why), index, first, count, sectors };
}

pub fn refuse_write(first: u64) {
    WRITES_REFUSED.fetch_add(1, Relaxed);
    LAST_WRITE_REFUSED.store(first, Relaxed);
}

pub fn count_write(index: usize, first: u64, data: &[u8]) {
    WRITES.fetch_add(1, Relaxed);
    if first < LOW_SECTORS && LOW_WRITES.fetch_add(1, Relaxed) < MOST_REPORTS {
        let (count, task) = (data.len() / disk::SECTOR, task::id());
        log!("[bdwr] dev {index} lba {first} x{count} task {task} <- {}", Hex(&data[..8]));
    }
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
