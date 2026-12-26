use core::arch::x86_64::{_mm_cvttss_si32, _mm_set_ss};

/// `as i32` first checks for numbers that do not fit, which costs a drawing loop more than the conversion.
#[inline]
pub fn whole(number: f32) -> i32 {
    // SAFETY: every processor with 64 bits has SSE.
    unsafe { _mm_cvttss_si32(_mm_set_ss(number)) }
}
