use alloc::vec::Vec;
use core::ffi::c_int;
use core::fmt::Write;

use super::{Arguments, calls};
use crate::bindings::{pci_device_t, utsname};
use crate::lock::Lock;
use crate::memory::frames;
use crate::processes::{Process, names};
use crate::task::account;
use crate::{acpi, blobs, bpf, call_ring, cpu, module, pci, random, timer, user};

const LONGEST_NAME: usize = 63;

struct Name {
    bytes: [u8; LONGEST_NAME],
    len: usize,
}

static HOST_NAME: Lock<Name> = Lock::new(Name::OSDEV);

impl Name {
    const OSDEV: Self = {
        let mut bytes = [0; LONGEST_NAME];
        let (start, _) = bytes.split_at_mut(5);
        start.copy_from_slice(b"osdev");
        Self { bytes, len: 5 }
    };

    fn copy() -> Self {
        let name = HOST_NAME.lock();
        Self { bytes: name.bytes, len: name.len }
    }

    fn get(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

fn set_host_name(a: &Arguments) -> Option<()> {
    let mut new = Name { bytes: [0; LONGEST_NAME], len: a.len(1).min(LONGEST_NAME) };
    user::read(a.word(0), &mut new.bytes[..new.len]).then_some(())?;
    new.len = new.get().iter().position(|&byte| byte == 0).unwrap_or(new.len);
    *HOST_NAME.lock() = new;
    Some(())
}

fn describe_system(a: &Arguments) -> Option<()> {
    let field = |text: &[u8]| {
        let mut field = [0; 65];
        field.iter_mut().zip(text).for_each(|(place, &byte)| *place = byte.cast_signed());
        field
    };
    a.write(
        0,
        utsname {
            sysname: field(b"OS-DEV"),
            nodename: field(Name::copy().get()),
            release: field(b"1.0"),
            version: field(b"#1 x86_64"),
            machine: field(b"x86_64"),
        },
    )
}

fn print_summary(a: &Arguments) -> Option<usize> {
    const MIB: u64 = 1 << 20;
    let (free, total) = (frames::bytes_free() / MIB, frames::bytes_of_ram() / MIB);
    let (seconds, tasks) = (timer::ticks() / timer::HZ, account::alive());
    a.print(1, a.small_len(2)?, |out| {
        writeln!(out, "RAM:    {free} MiB free / {total} MiB\nuptime: {seconds} s\ntasks:  {tasks}")
    })
}

fn print_tasks(a: &Arguments) -> Option<usize> {
    const STATES: [&str; 5] = ["ready", "run  ", "block", "dead ", "stop "];
    const DEAD: c_int = 3;
    let tasks = account::snapshot()?;
    a.print(1, a.small_len(2)?, |out| {
        for task in tasks.iter().filter(|task| task.state != DEAD) {
            let state = usize::try_from(task.state).ok().and_then(|state| STATES.get(state)).unwrap_or(&STATES[0]);
            write!(out, "  [{}] {state}  ", task.id)?;
            match Process::of(task.proc_.cast()) {
                Some(process) => writeln!(out, "{}", names(process).title.get().escape_ascii())?,
                None => writeln!(out, "(kernel)")?,
            }
        }
        Ok(())
    })
}

fn class_name(class: u8, kind: u8) -> Option<&'static str> {
    Some(match (class, kind) {
        (0x00, _) => "unclassified",
        (0x01, 0x01) => "IDE controller",
        (0x01, 0x06) => "SATA controller (AHCI)",
        (0x01, 0x08) => "NVMe controller",
        (0x01, _) => "storage controller",
        (0x02, _) => "Ethernet controller",
        (0x03, _) => "VGA display",
        (0x04, 0x01) => "audio controller",
        (0x04, _) => "multimedia controller",
        (0x05, _) => "memory controller",
        (0x06, 0x00) => "host bridge",
        (0x06, 0x01) => "ISA bridge",
        (0x06, 0x04) => "PCI bridge",
        (0x06, _) => "bridge",
        (0x07, _) => "communication controller",
        (0x0C, 0x03) => "USB controller",
        (0x0C, 0x05) => "SMBus controller",
        (0x0C, _) => "serial bus controller",
        _ => return None,
    })
}

fn vendor_name(vendor: u16) -> Option<&'static str> {
    Some(match vendor {
        0x8086 => "Intel",
        0x10EC => "Realtek",
        0x1AF4 => "Red Hat / virtio",
        0x1B36 => "Red Hat",
        0x1234 => "QEMU / Bochs",
        0x80EE => "VirtualBox",
        0x1022 => "AMD",
        0x106B => "Apple",
        _ => return None,
    })
}

pub fn print_devices(out: &mut dyn Write, devices: &[pci_device_t]) -> core::fmt::Result {
    for device in devices {
        let (class, vendor) = (class_name(device.class_id, device.subclass), vendor_name(device.vendor_id));
        write!(out, "{:02x}:{:02x}.{} ", device.bus, device.slot, device.func & 7)?;
        write!(out, "{:04x}:{:04x} class ", device.vendor_id, device.device_id)?;
        write!(out, "{:02x}:{:02x}  ", device.class_id, device.subclass)?;
        match (class, vendor) {
            (Some(class), Some(vendor)) => writeln!(out, "{class} ({vendor})")?,
            (name, vendor) => writeln!(out, "{}", name.or(vendor).unwrap_or("device"))?,
        }
    }
    if devices.is_empty() { out.write_str("  (no PCI devices)\n") } else { Ok(()) }
}

fn firmware_fact(question: c_int) -> i64 {
    match question {
        1 => acpi::count_objects(Some(::acpi::Kind::Device)).into(),
        2 => acpi::count_objects(Some(::acpi::Kind::Method)).into(),
        3 => acpi::has_object(*b"PCI0").into(),
        4 => acpi::has_object(*b"_SB_").into(),
        5 => acpi::aml_eval_s5(),
        6 => acpi::acpi_s5_values().into(),
        _ => acpi::count_objects(None).into(),
    }
}

fn module_name(path: &[u8]) -> &[u8] {
    const LONGEST: usize = 31;
    let name = path.rsplit(|&byte| byte == b'/').next().unwrap_or(path);
    let name = &name[..name.len().min(LONGEST)];
    match name.split_last_chunk::<3>() {
        Some((start, end)) if end.eq_ignore_ascii_case(b".ko") => start,
        _ => name,
    }
}

fn load_module(a: &Arguments) -> Option<i64> {
    let path = a.path(0)?;
    Some(module::load(&super::packed_files::read_whole(path.bytes())?, module_name(path.bytes())))
}

fn random_bytes(a: &Arguments, len: usize) -> Option<usize> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).ok()?;
    bytes.resize(len, 0);
    random::fill(&mut bytes);
    user::write(a.word(0), &bytes).then_some(len)
}

fn entropy(a: &Arguments) -> Option<()> {
    const MOST: usize = 256;
    let len = Some(a.len(1)).filter(|&len| len <= MOST)?;
    random_bytes(a, len).map(|_| ())
}

fn store_blob(a: &Arguments) -> Option<()> {
    a.can_write::<[u8; 32]>(2)?;
    let (hash, is_stored) = blobs::store(a.input(0, a.word(1) as u32 as usize)?);
    a.write(2, hash)?;
    is_stored.then_some(())
}

fn trace_calls(a: &Arguments) -> Option<()> {
    bpf::load_trace_of(a.input(0, a.len(1))?).then_some(())
}

calls! {
    SYS_sysinfo STDIO |a| => print_summary(a)?;
    SYS_uname NOTHING |a| => describe_system(a)?;
    SYS_sethostname NOTHING |a| => set_host_name(a)?;
    SYS_gethostname NOTHING |a| => { a.print(0, a.len(1), |out| write!(out, "{}", Name::copy().get().escape_ascii()))?; };
    SYS_ps PROC |a| => print_tasks(a)?;
    SYS_lspci RPATH |a| => a.print(0, a.small_len(1)?, |out| print_devices(out, pci::found()))?;
    SYS_reboot POWER |_a| => acpi::acpi_reboot();
    SYS_poweroff POWER |_a| => acpi::acpi_poweroff();
    SYS_acpi STDIO |a| => firmware_fact(a.int(0));
    SYS_insmod NOTHING |_a| => module::module_load_builtin();
    SYS_insmod_path NOTHING |a| => load_module(a)?;
    SYS_rmmod NOTHING |a| => module::unload(&a.text(0)?)?;
    SYS_getrandom STDIO |a| => { a.has(1).then_some(())?; random_bytes(a, a.len(1))? };
    SYS_getentropy STDIO |a| => entropy(a)?;
    SYS_cas_store WPATH |a| => store_blob(a)?;
    SYS_cas_fetch RPATH |a| => blobs::fetch(&a.read::<[u8; 32]>(0)?, a.output(1, a.word(2) as u32 as usize)?)?;
    SYS_bpf_trace NOTHING |a| => trace_calls(a)?;
    SYS_bpf_map_get NOTHING |a| => bpf::bpf_map_get(a.word(0) as u32);
    SYS_io_uring_enter STDIO |a| => call_ring::io_uring_enter(a.word(0));
    SYS_sched_getcpu NOTHING |_a| => cpu::this();
}
