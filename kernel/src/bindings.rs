mod types;
pub use types::*;

unsafe extern "C" {
    pub fn acpi_init();
    pub fn acpi_poweroff();
    pub fn acpi_reboot();
    pub fn ahci_init() -> core::ffi::c_int;
    pub fn ahci_selftest();
    pub fn app_spawn_named(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_spawn_named_arg(name: *const core::ffi::c_char, arg: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn app_spawn_linux_from_file(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub static mut g_lx_keytrace: core::ffi::c_int;
    pub static mut g_lx_out_log: core::ffi::c_int;
    pub fn app_last_spawn_pid() -> core::ffi::c_int;
    pub fn app_state_of(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_dump_threads(pid: core::ffi::c_int);
    pub fn app_stall_watchdog();
    pub fn app_out_to_of(a: *mut app_t) -> *mut app_t;
    pub fn app_pid_of(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_spawn_linux_from_file_arg(
        path: *const core::ffi::c_char, arg: *const core::ffi::c_char,
    ) -> core::ffi::c_int;
    pub fn app_spawn_linux_from_file_argv(
        path: *const core::ffi::c_char, args: *const *const core::ffi::c_char, n: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_set_env(variable: *const core::ffi::c_char);
    pub fn app_run_linux_sync(
        path: *const core::ffi::c_char, args: *const *const core::ffi::c_char, n: core::ffi::c_int,
        timeout_ms: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_take_pending() -> *mut app_t;
    pub fn app_take_browse(out: *mut core::ffi::c_char, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_title(a: *mut app_t) -> *const core::ffi::c_char;
    pub fn app_alive(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_shows_caret(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_reap(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_slot_max() -> core::ffi::c_int;
    pub fn app_exited_slot(i: core::ffi::c_int) -> *mut app_t;
    pub fn app_request_kill(a: *mut app_t);
    pub fn app_dirty_clear(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_render(a: *mut app_t, px: core::ffi::c_int, py: core::ffi::c_int, focused: core::ffi::c_int);
    pub fn app_key(a: *mut app_t, c: core::ffi::c_char);
    pub fn app_sel_begin(a: *mut app_t, row: core::ffi::c_int, col: core::ffi::c_int);
    pub fn app_sel_extend(a: *mut app_t, row: core::ffi::c_int, col: core::ffi::c_int);
    pub fn app_sel_commit(a: *mut app_t);
    pub fn app_sel_clear(a: *mut app_t);
    pub fn app_sel_word(a: *mut app_t, row: core::ffi::c_int, col: core::ffi::c_int);
    pub fn app_scroll_frac(a: *mut app_t, num: core::ffi::c_int, den: core::ffi::c_int);
    pub fn app_paste(a: *mut app_t);
    pub fn app_cols() -> core::ffi::c_int;
    pub fn app_rows() -> core::ffi::c_int;
    pub fn app_grid_cols(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_grid_rows(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_set_grid(a: *mut app_t, cols: core::ffi::c_int, rows: core::ffi::c_int);
    pub fn app_scm_take_memfd_idx(
        ep: core::ffi::c_int, base: *mut *mut core::ffi::c_void, size: *mut core::ffi::c_ulong,
        idx: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn memory_files_grown() -> core::ffi::c_ulong;
    pub fn memory_files_start();
    pub fn memory_files_selftest();
    pub fn app_memfd_obj_info(
        idx: core::ffi::c_int, base: *mut *mut core::ffi::c_void, size: *mut core::ffi::c_ulong,
        cap: *mut core::ffi::c_ulong,
    ) -> core::ffi::c_int;
    pub fn app_memfd_obj_ref(idx: core::ffi::c_int);
    pub fn app_memfd_obj_unref(idx: core::ffi::c_int);
    pub fn app_live_pids(out: *mut core::ffi::c_int, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_thread_count(pid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_biggest_pid() -> core::ffi::c_int;
    pub fn app_wait_summary(pid: core::ffi::c_int);
    pub fn app_fault_kinds(maj: *mut u64, min: *mut u64, cow: *mut u64, spur: *mut u64, repairs: *mut u64);
    pub fn mappings_test_library_address();
    pub fn app_memfd_mapper_at(
        mfd: core::ffi::c_int, off: core::ffi::c_ulong, out_va: *mut u64, out_phys: *mut u64,
    ) -> core::ffi::c_int;
    pub fn app_scm_give_kernel_memfd(
        ep: core::ffi::c_int, name: *const core::ffi::c_char, data: *const core::ffi::c_void, len: core::ffi::c_ulong,
    ) -> core::ffi::c_int;
    pub fn app_futex_dump();
    pub fn app_net_stall_watch();
    pub static mut g_net_trace: core::ffi::c_int;
    pub fn app_fd_obj(fd: core::ffi::c_int) -> core::ffi::c_int;
    pub fn app_set_next_env(e: *const core::ffi::c_char);
    pub fn app_set_next_cwd(p: *const core::ffi::c_char);
    pub fn descriptors_report(pid: core::ffi::c_int, why: *const core::ffi::c_char);
    pub fn app_gfx_get(
        a: *mut app_t, buf: *mut *mut u32, w: *mut core::ffi::c_int, h: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn app_caret_hidden(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_get_rawkb(a: *mut app_t) -> core::ffi::c_int;
    pub fn app_key_raw(a: *mut app_t, ev: core::ffi::c_ushort);
    pub fn app_set_mouse(a: *mut app_t, x: core::ffi::c_int, y: core::ffi::c_int, btn: core::ffi::c_int);
    pub fn app_add_mouse_rel(a: *mut app_t, dx: core::ffi::c_int, dy: core::ffi::c_int);
    pub fn ata_cache_selftest();
    pub fn ata_dma_selftest();
    pub fn ata_lba48_selftest();
    pub fn ata_diskbench();
    pub fn ata_io_stats(cmds: *mut u64, sectors: *mut u64, hits: *mut u64, cyc_xfer: *mut u64, cyc_hit: *mut u64);
    pub fn ata_dma_commands() -> u64;
    pub fn atapi_selftest();
    pub fn audio_init() -> core::ffi::c_int;
    pub fn audio_name() -> *const core::ffi::c_char;
    pub fn audio_selftest();
    pub fn bcache_init();
    pub fn bcache_selftest();
    pub fn partition_enumerate();
    pub fn blockdev_selftest();
    pub fn blockdev_readers_check();
    pub fn blockdev_enumerate();
    pub fn blockdev_mount_paths_report();
    pub fn bpf_jit_selftest();
    pub fn console_init();
    pub fn console_enable_gfx();
    pub fn console_gfx_release();
    pub fn kprintf(fmt: *const core::ffi::c_char, ...);
    pub fn console_selftest();
    pub fn console_panic_selftest();
    pub fn desktop_set_wallpaper(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn desktop_load_image(
        name: *const core::ffi::c_char, buf: *mut core::ffi::c_uint, cw: core::ffi::c_int, ch: core::ffi::c_int,
        outwh: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn desktop_wallpaper_sample(x: core::ffi::c_int, y: core::ffi::c_int) -> u32;
    pub fn dm_selftest();
    pub fn ehci_init() -> core::ffi::c_int;
    pub fn ehci_selftest();
    pub fn fat32_mount() -> core::ffi::c_int;
    pub fn fat32_journal_selftest();
    pub fn journal_selftest();
    pub fn display_console_start(wanted_width: core::ffi::c_int, wanted_height: core::ffi::c_int) -> core::ffi::c_int;
    pub fn fbcon_stats(chars: *mut u64, lines: *mut u64, scrolls: *mut u64, cyc_glyph: *mut u64, cyc_scroll: *mut u64);
    pub fn fb_init_mb(
        base: u64, w: core::ffi::c_int, h: core::ffi::c_int, pitch: core::ffi::c_int, bpp: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn fb_width() -> core::ffi::c_int;
    pub fn fb_height() -> core::ffi::c_int;
    pub fn fb_save_png(name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn fb_pixel(x: core::ffi::c_int, y: core::ffi::c_int, color: u32);
    pub fn fb_get_pixel(x: core::ffi::c_int, y: core::ffi::c_int) -> u32;
    pub fn fb_fill_rect(x: core::ffi::c_int, y: core::ffi::c_int, w: core::ffi::c_int, h: core::ffi::c_int, color: u32);
    pub fn fb_blit_scaled(
        x: core::ffi::c_int, y: core::ffi::c_int, src: *const u32, sw: core::ffi::c_int, sh: core::ffi::c_int,
        scale: core::ffi::c_int,
    );
    pub fn fb_set_clip(x0: core::ffi::c_int, y0: core::ffi::c_int, x1: core::ffi::c_int, y1: core::ffi::c_int);
    pub fn fb_reset_clip();
    pub fn fb_glyph_fg(x: core::ffi::c_int, y: core::ffi::c_int, c: core::ffi::c_char, fg: u32);
    pub fn fb_text(
        x: core::ffi::c_int, y: core::ffi::c_int, s: *const core::ffi::c_char, color: u32, scale: core::ffi::c_int,
    );
    pub fn fb_set_target(backbuffer: *mut u32);
    pub fn fb_present();
    pub fn fb_present_rect(x: core::ffi::c_int, y: core::ffi::c_int, w: core::ffi::c_int, h: core::ffi::c_int);
    pub fn svga_init();
    pub fn svga_selftest();
    pub fn virtio_gpu_init();
    pub fn virtio_gpu_selftest();
    pub fn virtio_gpu_has_3d() -> core::ffi::c_int;
    pub fn virtio_gpu_capset_id() -> u32;
    pub fn virtio_gpu_capset_size() -> u32;
    pub fn virtio_gpu_get_capset(id: u32, ver: u32, out: *mut core::ffi::c_void, out_len: u32) -> core::ffi::c_int;
    pub fn virtio_gpu_ctx_create(ctx_id: u32, name: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn virtio_gpu_ctx_destroy(ctx_id: u32) -> core::ffi::c_int;
    pub fn virtio_gpu_ctx_attach(ctx_id: u32, res_id: u32, attach: core::ffi::c_int) -> core::ffi::c_int;
    pub fn virtio_gpu_res_create_3d(
        ctx_id: u32, res_id: u32, target: u32, format: u32, bind: u32, w: u32, h: u32, depth: u32, array_size: u32,
        last_level: u32, nr_samples: u32, flags: u32,
    ) -> core::ffi::c_int;
    pub fn virtio_gpu_res_unref(res_id: u32) -> core::ffi::c_int;
    pub fn virtio_gpu_transfer_3d(
        ctx_id: u32, res_id: u32, to_host: core::ffi::c_int, x: u32, y: u32, z: u32, w: u32, h: u32, d: u32,
        offset: u64, level: u32, stride: u32, layer_stride: u32,
    ) -> core::ffi::c_int;
    pub fn virtio_gpu_submit_3d(ctx_id: u32, data: *const core::ffi::c_void, size: u32) -> core::ffi::c_int;
    pub fn virtio_gpu_attach_backing_sg(res_id: u32, phys: *const u64, len: *const u32, n: u32) -> core::ffi::c_int;
    pub fn floppy_init() -> core::ffi::c_int;
    pub fn floppy_selftest();
    pub fn fpu_init();
    pub fn gdbstub_arm();
    pub fn gdbstub_armed() -> core::ffi::c_int;
    pub fn gdt_init();
    pub fn hpet_init();
    pub fn inflate(
        src: *const u8, srclen: core::ffi::c_int, dst: *mut u8, dstcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn gz_deflate(
        src: *const u8, len: core::ffi::c_int, out: *mut u8, outcap: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn interrupts_init();
    pub fn interrupts_enable();
    pub fn irq_route_ioapic(line: u8);
    pub fn watchdog_enable(seconds: core::ffi::c_uint);
    pub fn ioapic_init();
    pub fn ioapic_present() -> core::ffi::c_int;
    pub fn keyboard_init();
    pub fn input_trygetchar() -> core::ffi::c_int;
    pub fn input_pop_raw() -> core::ffi::c_int;
    pub fn kheap_init();
    pub fn kmalloc(size: usize) -> *mut core::ffi::c_void;
    pub fn kfree(ptr: *mut core::ffi::c_void);
    pub static ksyms: [ksym; 0usize];
    pub static ksyms_count: core::ffi::c_int;
    pub fn backtrace(rip: core::ffi::c_ulong, rbp: core::ffi::c_ulong);
    pub fn linux_set_up_this_cpu();
    pub fn lx_syscall_top(most: core::ffi::c_int);
    pub fn lx_syscall_time_top(most: core::ffi::c_int);
    pub fn lx_syscalls_made() -> core::ffi::c_ulong;
    pub fn lx_fatal_signal(pid: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn lx_trace_dump_last(why: *const core::ffi::c_char, want: core::ffi::c_ulong);
    pub fn lx_trace_dump_pid(why: *const core::ffi::c_char, want: core::ffi::c_ulong, only_pid: core::ffi::c_int);
    pub fn linux_report_naps();
    pub static mut g_poll_trace: core::ffi::c_int;
    pub fn measure_init();
    pub fn measure_extend(
        pcr: core::ffi::c_int, data: *const core::ffi::c_void, len: u64, name: *const core::ffi::c_char,
    );
    pub fn module_selftest();
    pub fn native_calls_selftest();
    pub fn mouse_init();
    pub fn mouse_x() -> core::ffi::c_int;
    pub fn mouse_y() -> core::ffi::c_int;
    pub fn mouse_buttons() -> core::ffi::c_int;
    pub fn mouse_read_rel(dx: *mut core::ffi::c_int, dy: *mut core::ffi::c_int);
    pub fn mouse_read_wheel() -> core::ffi::c_int;
    pub fn mouse_paint_at(x: core::ffi::c_int, y: core::ffi::c_int);
    pub fn mouse_cursor_w() -> core::ffi::c_int;
    pub fn mouse_cursor_h() -> core::ffi::c_int;
    pub fn net_settings() -> net_settings_t;
    pub fn net_dhcp() -> core::ffi::c_int;
    pub fn net_demo();
    pub fn net_rx_service();
    pub fn netcon_task();
    pub fn http_get(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_get_sse(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, out: *mut core::ffi::c_char,
        max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn http_post(
        host: *const core::ffi::c_char, path: *const core::ffi::c_char, ctype: *const core::ffi::c_char,
        body: *const core::ffi::c_char, bodylen: core::ffi::c_int, out: *mut core::ffi::c_char, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn ws_open(url: *const core::ffi::c_char, status: *mut core::ffi::c_int) -> core::ffi::c_int;
    pub fn ws_exchange(
        id: core::ffi::c_int, sendbuf: *const core::ffi::c_char, sendtot: core::ffi::c_int,
        out: *mut core::ffi::c_char, outmax: core::ffi::c_int, nrecv: *mut core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn nic_init() -> core::ffi::c_int;
    pub fn nic_name() -> *const core::ffi::c_char;
    pub fn e1000_report();
    pub fn nvgpu_drm_ok() -> core::ffi::c_int;
    pub fn nvgpu_pci_bdf(bus: *mut core::ffi::c_uint, slot: *mut core::ffi::c_uint, func: *mut core::ffi::c_uint);
    pub fn nvgpu_pci_cfg(off: core::ffi::c_uint) -> u32;
    pub fn nvme_init() -> core::ffi::c_int;
    pub fn nvme_selftest();
    pub fn pci_read32(bus: u8, slot: u8, func: u8, off: u8) -> u32;
    pub fn pci_write32(bus: u8, slot: u8, func: u8, off: u8, v: u32);
    pub fn pci_enumerate();
    pub fn pci_selftest();
    pub fn pmm_init(multiboot_info_phys: u64);
    pub fn pmm_alloc_frame() -> u64;
    pub fn pmm_free_frame(phys: u64);
    pub fn pmm_addref(phys: u64);
    pub fn pmm_refcountable(phys: u64) -> core::ffi::c_int;
    pub fn pmm_total_bytes() -> u64;
    pub fn pmm_free_bytes() -> u64;
    pub fn random_init();
    pub fn random_bytes(buf: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
    pub fn rtc_now(t: *mut rtc_time);
    pub fn rtc_selftest();
    pub fn serial_enable_rx_irq();
    pub fn shm_selftest();
    pub static mut smp_cpu_count: core::ffi::c_int;
    pub static mut smp_selftest_cores: core::ffi::c_int;
    pub static mut smp_selftest_ok: core::ffi::c_int;
    pub fn smp_init();
    pub fn smp_current_cpu() -> core::ffi::c_int;
    pub fn smp_tlb_shootdown_selftest();
    pub fn smp_thread_spawn(fn_: smp_thread_fn, arg: *mut core::ffi::c_void) -> *mut smp_thread_t;
    pub fn smp_thread_yield();
    pub fn smp_thread_join(t: *mut smp_thread_t);
    pub fn beep(hz: u32, ms: u32);
    pub fn speaker_chime();
    pub fn strcmp(a: *const core::ffi::c_char, b: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn swap_out(phys: u64) -> core::ffi::c_int;
    pub fn sched_init();
    pub fn task_create(
        entry: ::core::option::Option<unsafe extern "C" fn()>, cr3: u64, proc_: *mut core::ffi::c_void,
    ) -> *mut task_t;
    pub fn task_create_stack(
        entry: ::core::option::Option<unsafe extern "C" fn()>, cr3: u64, proc_: *mut core::ffi::c_void,
        stack_size: core::ffi::c_int,
    ) -> *mut task_t;
    pub fn task_yield();
    pub fn task_exit();
    pub fn task_current_id() -> core::ffi::c_int;
    pub fn task_block();
    pub fn task_block_timeout(deadline_ms: u64);
    pub fn task_sleep_ms(ms: u64);
    pub fn task_stack_low_water(who: *mut *const core::ffi::c_char, total: *mut u64) -> u64;
    pub fn task_fs_base_selftest();
    pub fn task_count() -> core::ffi::c_int;
    pub fn sched_selftest();
    pub fn fpu_xsave_arm();
    pub fn idle_hlt();
    pub fn task_set_nice(nice: core::ffi::c_int) -> core::ffi::c_int;
    pub fn lock_selftest();
    pub fn timer_init();
    pub fn timer_calibrate_tsc();
    pub fn timer_ticks() -> u64;
    pub fn timer_ms() -> u64;
    pub fn timer_cycles_per_ms() -> u64;
    pub fn timer_hz() -> u32;
    pub fn timer_wait(ticks: u64);
    pub static mut g_unix_verbose: core::ffi::c_int;
    pub fn unix_listen(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn unix_recv(ep: core::ffi::c_int, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong) -> core::ffi::c_long;
    pub fn unix_close(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_readable(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_peer_pid(ep: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_send_ex(
        ep: core::ffi::c_int, buf: *const core::ffi::c_void, len: core::ffi::c_ulong, nb: core::ffi::c_int,
    ) -> core::ffi::c_long;
    pub fn unix_pending(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn unix_accept_nb(lid: core::ffi::c_int) -> core::ffi::c_int;
    pub fn usb_tablet_init() -> core::ffi::c_int;
    pub fn usb_tablet_poll();
    pub fn usb_kbd_init() -> core::ffi::c_int;
    pub fn usb_kbd_poll();
    pub fn usb_kbd_selftest();
    pub fn usb_storage_init() -> core::ffi::c_int;
    pub fn usb_storage_selftest();
    pub fn vdso_init();
    pub fn vfs_pread(
        name: *const core::ffi::c_char, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong, off: u64,
    ) -> core::ffi::c_long;
    pub fn vfs_list(out: *mut vfs_dirent, max: core::ffi::c_int) -> core::ffi::c_int;
    pub fn vfs_list_path(
        path: *const core::ffi::c_char, out: *mut vfs_dirent, max: core::ffi::c_int,
    ) -> core::ffi::c_int;
    pub fn vfs_read(
        name: *const core::ffi::c_char, buf: *mut core::ffi::c_void, max: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_write(
        name: *const core::ffi::c_char, buf: *const core::ffi::c_void, len: core::ffi::c_ulong,
    ) -> core::ffi::c_long;
    pub fn vfs_remove(name: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_mkdir(path: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn vfs_stat(path: *const core::ffi::c_char, st: *mut statx) -> core::ffi::c_int;
    pub fn vfs_df(freeb: *mut u64, totalb: *mut u64);
    pub fn vfs_rename(path: *const core::ffi::c_char, newname: *const core::ffi::c_char) -> core::ffi::c_long;
    pub fn files_selftest();
    pub fn virtio_blk_init() -> core::ffi::c_int;
    pub fn virtio_blk_selftest();
    pub fn virtio_console_init() -> core::ffi::c_int;
    pub fn virtio_console_selftest();
    pub fn virtio_rng_init() -> core::ffi::c_int;
    pub fn virtio_rng_selftest();
    pub fn vga_set_color(fg: vga_color, bg: vga_color);
    pub fn vmm_init();
    pub fn vmm_map(virt: u64, phys: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_create_address_space() -> u64;
    pub fn vmm_map_to(pml4_phys: u64, virt: u64, phys: u64, flags: u64) -> core::ffi::c_int;
    pub fn vmm_unmap(virt: u64);
    pub fn vmm_translate(virt: u64) -> u64;
    pub fn vmm_harden_kernel();
    pub fn kstack_selftest();
    pub fn vmm_hhdm_selftest();
    pub fn vmm_user_ok(ptr: u64, len: u64) -> core::ffi::c_int;
    pub fn vmm_tlb_shootdown_count() -> core::ffi::c_ulong;
    pub fn vmm_tlb_selftest() -> core::ffi::c_int;
    pub fn xhci_init() -> core::ffi::c_int;
    pub fn xhci_selftest();
    pub fn cpu_harden_ap();
    pub fn drm_is_node_path(path: *const core::ffi::c_char) -> core::ffi::c_int;
    pub fn drm_ioctl(fd: core::ffi::c_int, req: core::ffi::c_ulong, uarg: *mut core::ffi::c_void) -> core::ffi::c_long;
    pub fn drm_open_node() -> core::ffi::c_int;
    pub fn drm_close_node(id: core::ffi::c_int);
    pub fn drm_map_frame_ref(node: core::ffi::c_int, off: u64, page: u64) -> u64;
    pub fn drm_map_size(node: core::ffi::c_int, off: u64) -> u64;
    pub fn app_drm_prime_fd(bo_handle: u32) -> core::ffi::c_int;
    pub fn app_drm_prime_handle_of(fd: core::ffi::c_int) -> core::ffi::c_int;
}
