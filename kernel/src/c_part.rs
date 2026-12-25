use core::ffi::{c_char, c_int};

macro_rules! not_here {
    ($($name:ident)*) => {$(
        #[unsafe(no_mangle)]
        extern "C" fn $name() {
            panic!("{} is C, and these tests run without it", stringify!($name));
        }
    )*};
}

#[unsafe(no_mangle)]
extern "C" fn drm_is_node_path(_: *const c_char) -> c_int {
    0
}

not_here! {
    drm_open_node drm_close_node drm_ioctl drm_map_frame_ref drm_map_size

    nvgpu_drm_ok nvgpu_pci_bdf nvgpu_pci_cfg
}
