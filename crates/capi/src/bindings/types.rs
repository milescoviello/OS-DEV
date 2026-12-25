pub type tar_emit_fn = ::core::option::Option<
    unsafe extern "C" fn(
        ctx: *mut core::ffi::c_void,
        name: *const core::ffi::c_char,
        namelen: core::ffi::c_int,
        data: *const u8,
        datalen: core::ffi::c_int,
    ),
>;
pub type zip_emit_fn = ::core::option::Option<
    unsafe extern "C" fn(
        ctx: *mut core::ffi::c_void,
        name: *const core::ffi::c_char,
        namelen: core::ffi::c_int,
        data: *const u8,
        datalen: core::ffi::c_int,
    ),
>;
