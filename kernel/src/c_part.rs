use core::cell::UnsafeCell;
use core::ffi::{c_char, c_int};
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicI32, AtomicU8};

use crate::bindings::app;
use crate::processes::{MOST, Process};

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

#[repr(transparent)]
struct Table(UnsafeCell<MaybeUninit<[app; MOST]>>);

// SAFETY: tests that use processes take turns.
unsafe impl Sync for Table {}

#[unsafe(no_mangle)]
static apps: Table = Table(UnsafeCell::new(MaybeUninit::zeroed()));

#[unsafe(no_mangle)]
static g_lx_pollnap: [AtomicU8; 64] = [const { AtomicU8::new(0) }; 64];

switches! { g_lx_nappers g_net_trace g_lx_keytrace g_lx_out_log }

pub fn place(slot: usize) -> *mut app {
    assert!(slot < MOST);
    // SAFETY: the table has this many places.
    unsafe { apps.0.get().cast::<app>().add(slot) }
}

#[unsafe(no_mangle)]
extern "C" fn app_slot_of(program: *mut app) -> c_int {
    Process::of(program).map_or(-1, |process| process.slot() as c_int)
}

#[unsafe(no_mangle)]
extern "C" fn drm_is_node_path(_: *const c_char) -> c_int {
    0
}

not_here! {
    app_out_to_of app_current drm_open_node drm_close_node
    app_arg app_cr3 app_cwd_load app_cwd_str app_exe_str app_faults app_format_auxv app_format_fds
    app_format_limits app_format_maps app_format_pagemap app_format_smaps app_heap_bytes app_io_counts
    app_is_pledged app_ns_id app_oom_adj_get app_oom_adj_set app_oom_kill app_oom_score_of app_pgid_of
    app_pid_of app_pledge_format app_ppid app_promises app_request_kill app_set_traced app_sid_of
    app_sigfd_read app_sigfd_ready app_sstep_get app_task app_title app_vma_count console_write_n
    nvgpu_drm_ok nvgpu_pci_bdf nvgpu_pci_cfg syscall_histogram_format task_cont task_stop virtio_gpu_has_3d
}
