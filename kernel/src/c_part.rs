use core::ffi::{c_char, c_int};
use core::sync::atomic::AtomicI32;

macro_rules! not_here {
    ($($name:ident)*) => {$(
        #[unsafe(no_mangle)]
        extern "C" fn $name() {
            panic!("{} is C, and these tests run without it", stringify!($name));
        }
    )*};
}

macro_rules! switches {
    ($($name:ident)*) => {$(
        #[unsafe(no_mangle)]
        static $name: AtomicI32 = AtomicI32::new(0);
    )*};
}

switches! { g_wl_drm_enable }

#[unsafe(no_mangle)]
extern "C" fn drm_is_node_path(_: *const c_char) -> c_int {
    0
}

not_here! {
    drm_open_node drm_close_node drm_ioctl drm_map_frame_ref drm_map_size

    nvgpu_drm_ok nvgpu_pci_bdf nvgpu_pci_cfg

    wl_client_extent wl_client_layers wl_client_pid wl_client_title_of wl_client_used wl_client_window_ready
    wl_content_dirty wl_post_axis wl_post_button wl_post_key wl_post_motion wl_post_pointer_leave wl_set_focus_client
    wl_set_pointer_client
}
