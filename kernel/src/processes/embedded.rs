use core::ffi::{c_char, c_int};
use core::fmt::Write;

use capi::export;

#[repr(C)]
struct Bytes {
    start: *const u8,
    len: usize,
}

/// The layout is that of the table in `user_blob.asm`.
#[repr(C)]
pub struct Embedded {
    name: Bytes,
    title: Bytes,
    image: Bytes,
}

impl Bytes {
    fn get(&self) -> &'static [u8] {
        // SAFETY: the table holds only constants that are part of the kernel.
        unsafe { core::slice::from_raw_parts(self.start, self.len) }
    }
}

impl Embedded {
    pub fn title(&self) -> &'static [u8] {
        self.title.get()
    }

    pub fn image(&self) -> &'static [u8] {
        self.image.get()
    }
}

#[cfg(not(test))]
fn all() -> &'static [Embedded] {
    unsafe extern "C" {
        static embedded_programs: Embedded;
        static embedded_programs_end: Embedded;
    }
    // SAFETY: both labels belong to one table.
    unsafe {
        let start = &raw const embedded_programs;
        core::slice::from_raw_parts(start, (&raw const embedded_programs_end).offset_from_unsigned(start))
    }
}

#[cfg(test)]
fn all() -> &'static [Embedded] {
    &[]
}

pub fn find(name: &[u8]) -> Option<&'static Embedded> {
    all().iter().find(|program| program.name.get() == name)
}

export! {
    unsafe fn app_list_names(out: *mut c_char, size: c_int) -> c_int {
        crate::text::print_to(out, size, |out| {
            all().iter().enumerate().try_for_each(|(index, program)| {
                write!(out, "{}{}", if index > 0 { " " } else { "" }, program.name.get().escape_ascii())
            })
        })
    }
}
