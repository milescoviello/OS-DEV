use std::arch::x86_64::*;
use std::hint::black_box;

use crate::report::Report;

pub fn lxfault(_: &[String]) -> i32 {
    // SAFETY: the instruction ends the program with SIGILL.
    unsafe { std::arch::asm!("ud2", options(noreturn)) }
}

const VALUE: [u8; 32] = {
    let mut bytes = [0; 32];
    let mut at = 0;
    while at < 32 {
        bytes[at] = at as u8 * 7 + 1;
        at += 1;
    }
    bytes
};

fn matrix() -> [u8; 32] {
    std::array::from_fn(|at| (at * 31 + 5) as u8)
}

/// Bit by bit after the manual, to compare with the instruction.
fn affine(value: [u8; 32], matrix: [u8; 32], constant: u8) -> [u8; 32] {
    std::array::from_fn(|at| {
        let rows = &matrix[at / 8 * 8..][..8];
        let bit = |bit: usize| ((rows[7 - bit] & value[at]).count_ones() as u8 & 1) << bit;
        (0..8).map(bit).sum::<u8>() ^ constant
    })
}

#[target_feature(enable = "gfni,avx")]
fn affine_by_processor() -> [u8; 32] {
    let load = |bytes: &[u8; 32]| {
        // SAFETY: both have 32 bytes.
        unsafe { _mm256_loadu_si256(bytes.as_ptr().cast()) }
    };
    let result = _mm256_gf2p8affine_epi64_epi8::<0x3C>(load(&black_box(VALUE)), load(&black_box(matrix())));
    let mut out = [0; 32];
    // SAFETY: as above.
    unsafe { _mm256_storeu_si256(out.as_mut_ptr().cast(), result) };
    out
}

#[target_feature(enable = "avx2,fma,vaes,aes,pclmulqdq")]
fn run_vectors() -> bool {
    let ones = _mm256_set1_epi8(black_box(1));
    let sum = _mm256_extract_epi8::<31>(_mm256_add_epi8(ones, ones));
    let float = _mm_cvtss_f32(_mm_fmadd_ss(_mm_set_ss(black_box(2.0)), _mm_set_ss(3.0), _mm_set_ss(4.0)));
    let three = _mm_set_epi64x(0, black_box(3));
    let product = _mm_cvtsi128_si64(_mm_clmulepi64_si128::<0>(three, three));
    let narrow = _mm_aesenc_si128(_mm256_castsi256_si128(ones), three);
    let wide = _mm256_aesenc_epi128(ones, _mm256_broadcastsi128_si256(three));
    let is_same = _mm_movemask_epi8(_mm_cmpeq_epi8(narrow, _mm256_extracti128_si256::<1>(wide))) == 0xFFFF;
    sum == 2 && float == 10.0 && product == 5 && is_same
}

/// Firefox once died of a GFNI instruction that the processor had and the system had not switched on.
pub fn lxisa(_: &[String]) -> i32 {
    let mut report = Report::new("LXISA");
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("vaes") {
        // SAFETY: the processor has them.
        report.check(unsafe { run_vectors() }, "AVX2, FMA, PCLMULQDQ and VAES compute");
    } else {
        report.say("this processor has no AVX2, FMA or VAES, so nothing is known about them");
    }
    if is_x86_feature_detected!("gfni") && is_x86_feature_detected!("avx") {
        // SAFETY: the processor has them.
        report.check(unsafe { affine_by_processor() } == affine(VALUE, matrix(), 0x3C), "GFNI computes");
    } else {
        report.say("this processor has no GFNI, so nothing is known about it");
    }
    report.finish()
}
