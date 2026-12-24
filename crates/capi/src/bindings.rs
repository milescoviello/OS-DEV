unsafe extern "C" {
    pub fn url_split(
        url: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
    ) -> *const core::ffi::c_char;
    pub fn url_host_port(
        hostport: *const core::ffi::c_char,
        host: *mut core::ffi::c_char,
        hostsz: core::ffi::c_int,
        defport: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn url_request_path(path: *const core::ffi::c_char, out: *mut core::ffi::c_char, outsz: core::ffi::c_int);
    pub fn resolve_img_url(
        base: *const core::ffi::c_char,
        src: *const core::ffi::c_char,
        srcl: core::ffi::c_int,
        out: *mut core::ffi::c_char,
        outsz: core::ffi::c_int,
    ) -> core::ffi::c_int;
}
