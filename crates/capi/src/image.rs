use alloc::boxed::Box;
use core::ffi::c_int;
use core::ptr::null_mut;

use image::{Image, svg};

use crate::export;
use crate::memory::slice;

/// The pixels come from the same heap as the C side's `free` and `kfree`, which release them.
fn hand_over(image: Option<Image>, width: &mut c_int, height: &mut c_int) -> *mut u8 {
    let Some(image) = image else { return null_mut() };
    *width = image.width as c_int;
    *height = image.height as c_int;
    Box::into_raw(image.rgba.into_boxed_slice()).cast()
}

export! {
    unsafe fn decode_image(data: *const u8, len: c_int, ow: *mut c_int, oh: *mut c_int) -> *mut u8 {
        hand_over(image::decode(slice(data, len.max(0) as usize)), &mut *ow, &mut *oh)
    }
    unsafe fn decode_svg(data: *const u8, len: c_int, ow: *mut c_int, oh: *mut c_int) -> *mut u8 {
        hand_over(svg::decode(slice(data, len.max(0) as usize)), &mut *ow, &mut *oh)
    }
}
