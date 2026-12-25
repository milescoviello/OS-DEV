use core::ffi::{CStr, c_char, c_int, c_uint};

use web::{attributes, css, entity, http, reader};

use crate::export;
use crate::memory::{Buffer, bytes, slice_mut};

/// # Safety
/// `found` lies inside `text`, and `start` and `len` can be written.
unsafe fn give(found: Option<&[u8]>, start: *mut *const c_char, len: *mut c_int) -> c_int {
    let Some(found) = found else { return 0 };
    // SAFETY: passed on to the caller.
    unsafe {
        *start = found.as_ptr().cast();
        *len = found.len() as c_int;
    }
    1
}

export! {
    unsafe fn find_attr(
        a: *const c_char, n: c_int, name: *const c_char, val: *mut *const c_char, vlen: *mut c_int,
    ) -> c_int {
        give(attributes::find(bytes(a, n), CStr::from_ptr(name).to_bytes()), val, vlen)
    }
    unsafe fn find_href(a: *const c_char, n: c_int, val: *mut *const c_char, vlen: *mut c_int) -> c_int {
        give(attributes::find(bytes(a, n), b"href"), val, vlen)
    }
    unsafe fn has_attr(a: *const c_char, n: c_int, name: *const c_char) -> c_int {
        c_int::from(attributes::has(bytes(a, n), CStr::from_ptr(name).to_bytes()))
    }
    unsafe fn attr_int(a: *const c_char, n: c_int, name: *const c_char) -> c_int {
        attributes::number(bytes(a, n), CStr::from_ptr(name).to_bytes())
    }
    unsafe fn style_prop(
        s: *const c_char, n: c_int, prop: *const c_char, plen: c_int, vs: *mut c_int, ve: *mut c_int,
    ) -> c_int {
        let Some(value) = css::property(bytes(s, n), bytes(prop, plen)) else { return 0 };
        *vs = value.as_ptr().cast::<c_char>().offset_from(s) as c_int;
        *ve = *vs + value.len() as c_int;
        1
    }
    unsafe fn decode_utf8(s: *const c_char, maxlen: c_int, cp: *mut c_uint) -> c_int {
        let (code_point, len) = entity::utf8(bytes(s, maxlen));
        *cp = code_point;
        len as c_int
    }
    unsafe fn decode_entity(s: *const c_char, maxlen: c_int, out: *mut c_char) -> c_int {
        let Some((byte, len)) = entity::decode(bytes(s, maxlen)) else { return 0 };
        *out = byte as c_char;
        len as c_int
    }
    unsafe fn http_is_chunked(raw: *const c_char, hdr_end: c_int) -> c_int {
        c_int::from(http::is_chunked(bytes(raw, hdr_end)))
    }
    unsafe fn http_dechunk(body: *mut c_char, len: c_int, cap: c_uint) -> c_int {
        http::dechunk(slice_mut(body.cast(), len.max(0) as usize), cap as usize) as c_int
    }
    unsafe fn http_find_loc(raw: *const c_char, n: c_int, out: *mut c_char, max: c_int) -> c_int {
        let out = Buffer::new(out, max);
        let Some(location) = http::location(bytes(raw, n), out.room()) else { return 0 };
        out.set(location);
        1
    }
    unsafe fn reader_main_region(body: *const c_char, len: c_int, lo: *mut c_int, hi: *mut c_int) -> c_int {
        let Some(region) = reader::main_region(bytes(body, len)) else { return 0 };
        *lo = region.start as c_int;
        *hi = region.end as c_int;
        1
    }
}

export! {
    fn uni_to_ascii(v: c_uint) -> c_char { entity::ascii(v) as c_char }
}
