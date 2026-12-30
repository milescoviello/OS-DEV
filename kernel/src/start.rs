mod browser;
mod budget;
mod demos;
mod guards;
mod linux;
mod loader;
pub mod next;
mod options;
mod processors;
mod steps;
mod tools;
pub mod trial;

use core::sync::atomic::Ordering::Relaxed;

use alloc::vec::Vec;

use crate::cpu::{self, fault, fpu, gdb, hardware_watch, interrupt, io_apic, lockup, segments, start as other_cpus};
use crate::display::{self, virtio_gpu, vmware};
use crate::files;
use crate::input::{keyboard, mouse};
use crate::memory::{flush, frames, heap, image, space, stacks, time_page};
use crate::storage::{ahci, ata, boot_volume, cache, cd, floppy, known_names, list, nvme, raid, readers, sdhci};
use crate::task::{self, new::Plan};
use crate::timer::{self, clock_chip, hpet};
use crate::usb::{ehci, keyboard as usb_keyboard, tablet, uhci, xhci};
use crate::virtio::{block, console as virtio_console, entropy};
use crate::{
    acpi, audio, bpf, cards, console, console::last_log, descriptors, desktop, intel, ipc, linux_calls, log, mappings,
    measure, memory_files, module, native_calls, net, nvidia, pci, processes, random, serial, speaker, storage,
    text_screen, wifi, window,
};
use loader::{Framebuffer, Report};
use options::Options;
use text_screen::Colour;

const SMALL_STACK: u64 = 64 * 1024;
const LARGE_STACK: u64 = 512 * 1024;

#[cfg(not(test))]
core::arch::global_asm!(include_str!("start/boot.s"), start_kernel = sym start_kernel, options(att_syntax));

/// # Safety
/// The boot code calls it once, with what the boot loader left in its registers.
unsafe extern "C" fn start_kernel(info: u32, magic: u32) -> ! {
    budget::start();
    console::start();
    // SAFETY: passed on to the caller.
    let report = unsafe { loader::read(magic, info) };
    let options = Options::parse(report.command_line);
    set_switches(&options);
    text_screen::set_colour(Colour::LightCyan, Colour::Black);
    log!("OS-DEV  -  x86_64 kernel");
    text_screen::set_colour(Colour::LightGrey, Colour::Black);
    log!("========================\n");
    start_machine(&report);
    stop_for_debugging(&options);
    start_tasks();
    start_screen(report.framebuffer, options.screen);
    log!("[ ok ] full bring-up complete ({} MiB RAM).\n", frames::bytes_of_ram() >> 20);
    test_limits(&options);
    demos::show_preemption();
    demos::show_isolation();
    start_devices(&options);
    start_network(&options);
    cache::start();
    known_names::start();
    task::new::spawn(storage::flush_regularly, Plan { stack_size: SMALL_STACK, ..Plan::KERNEL });
    task::new::spawn(processes::end::clean_up_forever, Plan { stack_size: LARGE_STACK, ..Plan::KERNEL });
    block::start();
    nvme::start();
    sdhci::start();
    virtio_gpu::prepare();
    start_usb(&options);
    if let Some(name) = options.root() {
        storage::mount::use_as_root(name);
    }
    net::lease::disks_are_there();
    if options.starts_linux() {
        linux::run_programs(&options);
    }
    show_boot_volume(&options);
    start_disks(&options);
    start_graphics(&options);
    test_disks(&options);
    test_kernel(&options);
    budget::report("the desktop is taking over");
    if options.watchdog {
        lockup::watch();
    }
    if options.stucktest {
        lockup::lock_up();
    }
    log!("[main] launching the desktop environment...");
    speaker::chime();
    wifi::start(use_new_address);
    desktop::start();
    other_cpus::work()
}

fn set_switches(options: &Options) {
    let switches = [
        (options.nodma, &ata::READS_BY_DMA, false),
        (options.lxout || options.lxask, &window::show::LOGS_OUTPUT, true),
        (options.lxnettrace, &descriptors::transfer::LOGS_NETWORK, true),
        (options.polltrace, &linux_calls::waiting::LOGS_POLLS, true),
        (options.unixverbose, &ipc::socket::LOGS_SOCKETS, true),
        (options.lxhist, &processes::report::LOGS_CALL_COUNTS, true),
        (options.lxstall, &processes::report::LOGS_SILENCE, true),
        (options.nogpu, &intel::IS_LEFT_ALONE, true),
    ];
    for (_, switch, value) in switches.into_iter().filter(|(is_set, ..)| *is_set) {
        switch.store(value, Relaxed);
    }
    if options.gdbstub {
        gdb::arm();
    }
}

fn start_machine(report: &Report) {
    segments::start();
    interrupt::start();
    linux_calls::set_up_this_cpu();
    fpu::start();
    task::use_whole_float_state();
    cpu::turn_on_guards();
    cpu::allow_combined_writes();
    log!("[ ok ] CPU hardening: {}", cpu::Guards);
    timer::start();
    keyboard::start();
    cpu::enable_interrupts();
    timer::calibrate();
    serial::receive_by_interrupt();
    // SAFETY: only the kernel's image and what the boot loader left are in the memory.
    unsafe { frames::start(report.usable_memory(), report.kept_memory(), &report.firmware_memory) };
    let last_log = last_log::reserve(report.usable_memory());
    space::start();
    heap::start();
    if let Some(place) = last_log {
        // SAFETY: the frames were kept for it, and the window has all memory now.
        unsafe { last_log::start(&place) };
    }
    // SAFETY: the frames of these images are kept above.
    unsafe { storage::memory::keep_loaded(report.disk_images()) };
    next::keep(report);
    acpi::start(report.firmware_tables);
    hpet::start();
    other_cpus::start_others();
    io_apic::start();
    if io_apic::is_present() {
        const TIMER: u8 = 0;
        const KEYBOARD: u8 = 1;
        const SERIAL: u8 = 4;
        [TIMER, KEYBOARD, SERIAL].into_iter().for_each(interrupt::move_isa_line_to_io_apic);
        log!(
            "[ ok ] ISA IRQs 0 (PIT), 1 (keyboard), 4 (serial) routed via the I/O APIC (off the 8259 PIC; GSI + \
             polarity/trigger from the ACPI MADT).\n"
        );
    }
}

fn stop_for_debugging(options: &Options) {
    if let Some(seconds) = options.trial() {
        trial::begin(seconds);
    }
    if options.watchdog {
        hardware_watch::start();
        fault::restart_after_panic();
    }
    if gdb::is_armed() {
        log!("[gdbstub] waiting for gdb on COM2 (target remote :PORT); 'continue' resumes boot");
        cpu::breakpoint();
    }
}

fn start_tasks() {
    random::start();
    time_page::start();
    measure::start();
    measure::extend(measure::KERNEL, image::measured(), b"kernel");
    image::harden();
    stacks::test();
    task::new::adopt_first_cpu(crate::memory::tables::root());
    serial::send_later();
    memory_files::start();
    trial::watch();
}

fn start_screen(framebuffer: Option<Framebuffer>, wanted: [u16; 2]) {
    if let Some(Framebuffer { address, size, row_bytes, bits }) = framebuffer
        && display::use_loaders(address, size, row_bytes, bits).is_some()
    {
        let [width, height] = size;
        log!("[ ok ] Multiboot framebuffer {width}x{height} {bits}-bpp @ {address:#x} -- bare-metal graphics path");
    }
    if display::console::start(wanted).is_some() {
        console::use_framebuffer();
        text_screen::set_colour(Colour::LightCyan, Colour::Black);
    }
    log!("OS-DEV  -  x86_64 kernel  (graphical console)");
    log!("=============================================\n");
    other_cpus::test_flush();
}

fn test_limits(options: &Options) {
    if options.kstackover {
        task::new::spawn(guards::overflow_the_stack, Plan::KERNEL);
    }
    if options.ustackover {
        processes::start::embedded(b"crash", b"stack", None);
    }
    if options.wxtest {
        guards::run_data();
    }
    if options.smeptest {
        guards::run_page_of_a_program();
    }
    if options.smpthreadtest {
        processors::test_threads();
    }
    if options.smpschedtest {
        processors::test_scheduler();
    }
    if options.journalguest {
        boot_volume::test_journal();
    }
}

fn start_devices(options: &Options) {
    log!("[ ok ] PCI devices on the bus:");
    pci::log_devices();
    log!("");
    if nvidia::start(options.nvexec).is_none() {
        log!("[nv] no NVIDIA card to drive");
    }
    acpi::laptop::start();
    audio::start();
    log!("[ ok ] audio output: {}", audio::name());
    audio::self_test();
    bpf::test();
}

fn use_new_address() {
    net::clock::set();
    if net::lease::has_disks() && files::status(b"/disk2/etc", true).is_ok() {
        linux::name_the_servers();
    }
}

fn keep_address() {
    net::lease::keep(use_new_address);
}

fn start_network(options: &Options) {
    let has_card = cards::is_there();
    if !options.netcon || options.starts_linux() {
        let is_leased = has_card && net::lease::get().is_some();
        match (has_card, is_leased) {
            (true, true) => log!("[net] {} up, IP = {} (DHCP)", cards::name(), net::own_address()),
            (true, false) => log!("[net] {} up, but no DHCP server gave it an address yet", cards::name()),
            (false, _) => log!("[net] no NIC"),
        }
    }
    task::new::spawn(net::serve, Plan { stack_size: SMALL_STACK, ..Plan::KERNEL });
    if has_card {
        task::new::spawn(keep_address, Plan { stack_size: SMALL_STACK, ..Plan::KERNEL });
    }
    if has_card && !options.nonetdemo {
        net::clock::set();
    }
    if options.netcon {
        if let Some(key) = options.console_key() {
            net::console::lock_with(key);
        }
        task::new::spawn(net::console::serve_console, Plan { stack_size: SMALL_STACK, ..Plan::KERNEL });
    }
    if options.nonetdemo {
        let state = if has_card { "initialised" } else { "absent" };
        log!("[net] boot network self-test skipped (-append nonetdemo); NIC {state}\n");
    } else if !options.netcon {
        task::new::spawn(net::check::test, Plan { stack_size: LARGE_STACK, ..Plan::KERNEL });
    }
}

fn show_boot_volume(options: &Options) {
    const MOST_FILES: usize = 32;
    let Some(source) = boot_volume::mount(!options.nodisk) else {
        return log!("[warn] no FAT32 disk found (run with a disk image).\n");
    };
    log!("[ ok ] mounted FAT32 volume ({source}).\n");
    if options.fatjournaltest {
        boot_volume::test_file_journal();
    }
    let mut found: Vec<(Vec<u8>, u64)> = Vec::new();
    let listed = files::list(b"", &mut |entry| {
        let slash: &[u8] = if entry.is_directory { b"/" } else { b"" };
        found.push(([entry.name, slash].concat(), entry.size));
        found.len() < MOST_FILES
    });
    if listed.is_ok() {
        log!("  / contains {} file(s):", found.len());
    }
    for (name, size) in found {
        log!("    {}  ({size} bytes)", name.escape_ascii());
    }
    let mut start = [0; 255];
    if let Ok(len) = files::read_once(b"README.TXT", &mut start) {
        log!("  --- README.TXT ---");
        console::write(&start[..len]);
        log!("  -------------------\n");
    }
}

fn start_disks(options: &Options) {
    list::log_ata_drives();
    log!("");
    if options.nodisk {
        log!(
            "[boot] nodisk: skipping ALL disk-write self-tests (ata/ahci/nvme/virtio-blk/blockdev/raid) — real disks \
             left untouched"
        );
    } else {
        ata::test_dma();
        ata::test_large_disk();
        ata::test_cache();
    }
    ahci::self_test();
    cd::self_test();
    entropy::start();
    virtio_console::start();
    floppy::start();
    if !options.nodisk {
        block::self_test();
        nvme::self_test();
        floppy::self_test();
    }
    entropy::self_test();
    virtio_console::test();
}

fn start_graphics(options: &Options) {
    virtio_gpu::prepare();
    virtio_gpu::test();
    linux::run_graphics_programs(options);
    vmware::start();
    vmware::test();
    _ = intel::started();
}

fn start_usb(options: &Options) {
    if options.nousb {
        mouse::start();
        return log!("[usb] nousb: the controllers stay as the firmware left them");
    }
    if tablet::start().is_some() {
        log!("[ ok ] USB tablet active (absolute pointer).");
    } else {
        mouse::start();
        log!("[ ok ] PS/2 mouse on IRQ12 (relative fallback).");
    }
    uhci::start();
    uhci::test_disk(!options.nodisk);
    usb_keyboard::start();
    usb_keyboard::self_test();
    ehci::start();
    ehci::self_test(!options.nodisk);
    xhci::start();
    xhci::self_test(!options.nodisk);
}

fn test_disks(options: &Options) {
    list::log_all();
    if !options.nodisk {
        storage::self_test();
        raid::self_test();
    }
    log!("");
}

fn test_kernel(options: &Options) {
    if options.selftest {
        task::account::test();
        clock_chip::test();
        pci::self_test();
        task::lock_test::test();
        console::selftest::write_from_many_tasks();
        flush::test();
        console::selftest::print_from_within_a_line();
        console::selftest::print_while_another_task_holds_the_console();
    }
    memory_files::self_test::test();
    image::test_window();
    if options.faultvaddr {
        mappings::report::test_library_address();
    }
    if options.readers {
        readers::check();
    }
    files::check::run();
    ipc::shared_memory::test();
    task::thread_pointer::test();
    module::test();
    native_calls::check::test();
    if options.featuretest {
        native_calls::check::test_features();
    }
}
