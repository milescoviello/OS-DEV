macro_rules! not_here {
    ($($name:ident)*) => {$(
        #[unsafe(no_mangle)]
        extern "C" fn $name() {
            panic!("{} is C, and these tests run without it", stringify!($name));
        }
    )*};
}

not_here! {
    nvdrm_ioctl nvgpu_drm_ok nvgpu_pci_bdf nvgpu_pci_cfg
}
