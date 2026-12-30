mod controller;
mod host;
pub mod laptop;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_int, c_long};

use acpi::{ApicRecord, Data, Fixed, Kind, Namespace, Reset, Root, State, apic_records, hpet_address, table_addresses};
use core::fmt::{self, Write};

use crate::cpu::halt;
use crate::log;
use crate::memory::{map_device, physical};
use crate::once::Once;
use crate::port::Port;
use crate::{console, serial, storage, timer};

const HEADER: usize = 36;
const LARGEST_TABLE: usize = 16 << 20;
const EXTENDED_BIOS_SEGMENT: u64 = 0x40E;
const EXTENDED_BIOS_SIZE: u64 = 1024;
const BIOS: core::ops::Range<u64> = 0xE0000..0x10_0000;
const ROOT_ALIGN: usize = 16;

const SLEEP: u16 = 1 << 13;
const RESET_CONTROL: u16 = 0xCF9;
const FULL_RESET: u8 = 0x06;
const KEYBOARD_COMMAND: u16 = 0x64;
const PULSE_RESET_LINE: u8 = 0xFE;
const EMULATOR_POWER_OFF: [(u16, u16); 3] = [(0x604, 0x2000), (0xB004, 0x2000), (0x4004, 0x3400)];

struct Firmware {
    fixed: Fixed,
    sleep: Option<[u8; 2]>,
    namespace: Option<Namespace<'static>>,
}

static FIRMWARE: Once<Option<Firmware>> = Once::new();

fn bytes(start: u64, len: usize) -> &'static [u8] {
    // SAFETY: the firmware's tables are in memory that the kernel never gives out, and nothing writes to them.
    unsafe { physical(start, len) }
}

/// UEFI tells the boot loader where the tables are, and the old places can be empty.
static ROOT_FROM_LOADER: Once<Option<Root>> = Once::new();

fn root() -> Option<Root> {
    if let Some(root) = ROOT_FROM_LOADER.done().copied().flatten() {
        return Some(root);
    }
    let segment = u16::from_le_bytes(*bytes(EXTENDED_BIOS_SEGMENT, 2).first_chunk()?);
    let extended = u64::from(segment) << 4;
    let places = [(segment != 0).then_some(extended..extended + EXTENDED_BIOS_SIZE), Some(BIOS)];
    places.into_iter().flatten().find_map(|place| {
        (place.start..place.end).step_by(ROOT_ALIGN).find_map(|start| Root::parse(bytes(start, Root::SIZE)))
    })
}

fn table(address: u64) -> Option<&'static [u8]> {
    let len = u32::from_le_bytes(*bytes(address, HEADER)[4..].first_chunk()?) as usize;
    (HEADER..LARGEST_TABLE).contains(&len).then(|| bytes(address, len))
}

fn find(root: Root, signature: [u8; 4]) -> Option<&'static [u8]> {
    let short = Some(u64::from(root.short)).filter(|&address| address != 0);
    [(root.long, b"XSDT"), (short, b"RSDT")].into_iter().find_map(|(address, kind)| {
        let list = table(address?).filter(|list| list.starts_with(kind))?;
        table_addresses(list).find_map(|address| table(address).filter(|table| table.starts_with(&signature)))
    })
}

/// By the names that Linux gives them: the later ones of a kind get a number.
pub fn tables() -> impl Iterator<Item = (String, &'static [u8])> {
    let mut seen: Vec<[u8; 4]> = Vec::new();
    all_tables().map(move |table| {
        let signature = table[..4].first_chunk().copied().unwrap_or_default();
        let before = seen.iter().filter(|&&other| other == signature).count();
        seen.push(signature);
        let name = String::from_utf8_lossy(&signature);
        (if before == 0 && &signature != b"SSDT" { name.into() } else { format!("{name}{}", before + 1) }, table)
    })
}

/// The one with the definitions is only named in another, and not in the list.
fn all_tables() -> impl Iterator<Item = &'static [u8]> {
    let definitions = firmware().map(|firmware| firmware.fixed.definitions).and_then(table);
    let list = root().and_then(|root| {
        let short = Some(u64::from(root.short)).filter(|&address| address != 0);
        [(root.long, b"XSDT"), (short, b"RSDT")]
            .into_iter()
            .find_map(|(address, kind)| table(address?).filter(|list| list.starts_with(kind)))
    });
    definitions.into_iter().chain(list.into_iter().flat_map(table_addresses).filter_map(table))
}

fn apics() -> impl Iterator<Item = ApicRecord> {
    apic_records(root().and_then(|root| find(root, *b"APIC")).unwrap_or_default())
}

fn read_firmware() -> Option<Firmware> {
    let Some(root) = root() else {
        log!("[acpi] no RSDP found (poweroff falls back to emulator ports).");
        return None;
    };
    let Some(fixed) = find(root, *b"FACP").and_then(Fixed::parse) else {
        log!("[acpi] no FADT found.");
        return None;
    };
    let definitions = Some(fixed.definitions).filter(|&address| address != 0).and_then(table);
    let definitions = definitions.filter(|table| table.starts_with(b"DSDT"));
    let namespace = definitions.map(Namespace::parse);
    if let Some(namespace) = &namespace {
        log!(
            "[ ok ] ACPI AML: parsed DSDT namespace -- {} objects ({} devices, {} methods)",
            namespace.objects.len(),
            namespace.of_kind(Kind::Device).count(),
            namespace.of_kind(Kind::Method).count()
        );
        test_methods();
    }
    let sleep = definitions.and_then(acpi::sleep_values);
    match sleep {
        Some([value, _]) => log!(
            "[ ok ] ACPI: S5 power-off ready (PM1a={:#x} SLP_TYPa={value}){}.",
            fixed.power_controls[0],
            if fixed.reset.is_some() { ", reset reg present" } else { "" }
        ),
        None => log!("[acpi] FADT found but \\_S5 not parsed; using emulator poweroff fallback."),
    }
    Some(Firmware { fixed, sleep, namespace })
}

fn test_methods() {
    const FACTORIAL: &[u8] = b"\xA0\x07\x95\x68\x0A\x02\xA4\x01\xA4\x77\x68FACT\x74\x68\x01\x00\x00";
    const SUM: &[u8] = b"\x70\x00\x60\x70\x68\x61\xA2\x0A\x94\x61\x00\x72\x60\x61\x60\x76\x61\xA4\x60";
    let mut state = State::new();
    let added = state.add_method(*b"FACT", 1, FACTORIAL).and_then(|()| state.add_method(*b"SUMN", 1, SUM));
    let mut call = |name| state.call(name, &[Data::Integer(5)], &mut host::Hardware::default());
    let (factorial, sum) = (call("\\FACT"), call("\\SUMN"));
    if added.is_ok() && factorial == Ok(Data::Integer(120)) && sum == Ok(Data::Integer(15)) {
        log!(
            "[ ok ] ACPI AML eval: FACT(5)=120 (recursion/If) + SUMN(5)=15 (While/Store/Add) -- AML method evaluation \
             OK"
        );
    } else {
        log!("[acpi-aml] AML EVAL FAILED: FACT(5)={factorial:?} (want 120) SUMN(5)={sum:?} (want 15)");
    }
}

fn firmware() -> Option<&'static Firmware> {
    FIRMWARE.get(read_firmware).as_ref()
}

fn namespace() -> Option<&'static Namespace<'static>> {
    firmware()?.namespace.as_ref()
}

pub fn has_object(name: [u8; 4]) -> bool {
    namespace().is_some_and(|namespace| namespace.objects.iter().any(|object| object.name == name))
}

pub fn print_objects(out: &mut impl Write) -> fmt::Result {
    let objects = namespace().map_or(&[][..], |namespace| &namespace.objects);
    let count = |wanted| objects.iter().filter(|object| object.kind == wanted).count();
    let (devices, methods) = (count(Kind::Device), count(Kind::Method));
    writeln!(out, "DSDT AML namespace: {} objects ({devices} devices, {methods} methods)", objects.len())?;
    for object in objects {
        let kind = match object.kind {
            Kind::Scope => "Scope",
            Kind::Device => "Device",
            Kind::Method => "Method",
            Kind::Name => "Name",
            Kind::Region => "OpRegion",
            Kind::Field => "Field",
            Kind::Processor => "Processor",
            Kind::PowerResource => "PowerRes",
            Kind::ThermalZone => "ThermalZone",
            Kind::Mutex => "Mutex",
            Kind::Event => "Event",
        };
        writeln!(out, "{kind}\t{}", object.name.escape_ascii())?;
    }
    Ok(())
}

pub fn power_off() -> ! {
    let _still = storage::stop();
    console::last_log::say_goodbye();
    serial::send_all_now();
    let write = |port, value| {
        // SAFETY: the firmware, or one of the emulators, turns the machine off through this port.
        unsafe { Port::<u16>::new(port) }.write(value);
    };
    if let Some(Firmware { fixed, sleep: Some(values), .. }) = firmware() {
        let ports = fixed.power_controls.into_iter().zip(values).take_while(|(port, _)| *port != 0);
        ports.for_each(|(port, value)| write(port, u16::from(*value) << 10 | SLEEP));
    }
    EMULATOR_POWER_OFF.iter().for_each(|&(port, value)| write(port, value));
    halt()
}

pub fn restart() -> ! {
    let _still = (!console::is_panicking()).then(storage::stop);
    if !console::is_panicking() {
        console::last_log::say_goodbye();
    }
    serial::send_all_now();
    restart_now()
}

/// A card that is stuck keeps its power through a usual restart and is as stuck afterwards. The memory with the log of
/// this kernel loses its content.
pub fn restart_with_power_cut() -> ! {
    const PREPARE: u8 = 0x0A;
    const CUT_POWER: u8 = 0x0E;
    const MOST_MS: u64 = 1000;
    // SAFETY: the chipset restarts the machine through this port.
    let control = unsafe { Port::<u8>::new(RESET_CONTROL) };
    control.write(PREPARE);
    control.write(CUT_POWER);
    let is_over = timer::time_limit(MOST_MS, timer::cycles_per_ms());
    while !is_over() {
        core::hint::spin_loop();
    }
    restart_now()
}

pub fn restart_now() -> ! {
    let write = |port, value| {
        // SAFETY: the firmware, the chipset or the keyboard controller restarts the machine through this port.
        unsafe { Port::<u8>::new(port) }.write(value);
    };
    match firmware().and_then(|firmware| firmware.fixed.reset) {
        Some(Reset { is_port: true, address, value }) => write(address as u16, value),
        Some(Reset { address, value, .. }) => {
            // SAFETY: the firmware says that a write here restarts the machine.
            unsafe { map_device::<u8>(address..address + 1).write_volatile(value) };
        }
        None => {}
    }
    write(RESET_CONTROL, FULL_RESET);
    write(KEYBOARD_COMMAND, PULSE_RESET_LINE);
    halt()
}

pub fn cpus() -> impl Iterator<Item = u8> {
    apics().filter_map(|record| if let ApicRecord::Cpu { id } = record { Some(id) } else { None })
}

pub fn io_apic() -> Option<(u32, u32)> {
    apics().find_map(|record| match record {
        ApicRecord::IoApic { address, first_input } => Some((address, first_input)),
        _ => None,
    })
}

pub fn input_of_line(wanted: u8) -> Option<(u32, u16)> {
    apics().find_map(|record| match record {
        ApicRecord::Override { line, input, flags } if line == wanted => Some((input, flags)),
        _ => None,
    })
}

pub fn hpet() -> Option<u64> {
    find(root()?, *b"HPET").and_then(hpet_address)
}

fn packed([a, b]: [u8; 2]) -> c_long {
    c_long::from(a) | c_long::from(b) << 8
}

pub fn acpi_s5_values() -> c_int {
    firmware().and_then(|firmware| firmware.sleep).map_or(-1, |values| packed(values) as c_int)
}

pub fn aml_eval_s5() -> c_long {
    namespace().and_then(Namespace::sleep_values).map_or(-1, packed)
}

pub fn count_objects(kind: Option<Kind>) -> c_int {
    let objects = namespace().map_or(&[][..], |namespace| &namespace.objects);
    objects.iter().filter(|object| kind.is_none_or(|kind| object.kind == kind)).count() as c_int
}

pub fn acpi_poweroff() {
    power_off()
}

pub fn acpi_reboot() {
    restart()
}

pub fn start(root: Option<&[u8]>) {
    ROOT_FROM_LOADER.get(|| Root::parse(root?));
    firmware();
}
