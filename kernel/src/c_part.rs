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
    desktop_load_image desktop_set_wallpaper drm_open_node drm_close_node drm_ioctl drm_map_frame_ref drm_map_size fb_save_bmp fb_save_bmp_buf
    fb_save_png
    nvgpu_drm_ok nvgpu_pci_bdf nvgpu_pci_cfg virtio_gpu_has_3d
}
