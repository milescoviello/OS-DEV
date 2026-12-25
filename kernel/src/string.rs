use core::cmp::Ordering;
use core::ffi::{CStr, c_char, c_int};

use capi::export;

export! {
    unsafe fn strcmp(a: *const c_char, b: *const c_char) -> c_int {
        match CStr::from_ptr(a).cmp(CStr::from_ptr(b)) {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }
    }
}
