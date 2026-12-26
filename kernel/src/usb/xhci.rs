use core::sync::atomic::{Ordering::*, fence};

use usb::Data;
use usb::descriptor::{DISK, Endpoint};
use usb::request::Setup;

use super::{Found, Host, MOST_PORTS, Target, XHCI, firmware, wait, wait_for_devices};
use crate::lock::TaskLock;
use crate::log;
use crate::memory::PAGE;
use crate::pci;
use crate::shared::{Buffer, Shared};
use crate::task::sleep_ms;
use crate::timer::poll;

const CLASS: [u8; 3] = [0x0C, 0x03, 0x30];
const REGISTERS: u64 = 0x10000;

const VERSION: usize = 0x02;
const LIMITS: usize = 0x04;
const SCRATCH: usize = 0x08;
const FEATURES: usize = 0x10;
const HAS_LARGE_CONTEXTS: u32 = 1 << 2;
const CAN_SWITCH_POWER: u32 = 1 << 3;
const DOORBELLS: usize = 0x14;
const RUNTIME: usize = 0x18;

const COMMAND: usize = 0x00;
const STATUS: usize = 0x04;
const COMMAND_RING: usize = 0x18;
const DEVICE_LIST: usize = 0x30;
const SLOTS: usize = 0x38;
const FIRST_PORT: usize = 0x400;
const PORT: usize = 0x10;
const MOST_SLOTS: u8 = 64;

const RUNS: u32 = 1 << 0;
const RESETS: u32 = 1 << 1;
const IS_HALTED: u32 = 1 << 0;
const HAS_HOST_ERROR: u32 = 1 << 2;
const IS_NOT_READY: u32 = 1 << 11;

const IS_CONNECTED: u32 = 1 << 0;
const IS_ENABLED: u32 = 1 << 1;
const RESETS_PORT: u32 = 1 << 4;
const HAS_POWER: u32 = 1 << 9;
const HAS_RESET: u32 = 1 << 21;
const CHANGES: u32 = 0x7F << 17;

const EVENT_LIST_SIZE: usize = 0x28;
const EVENT_LIST: usize = 0x30;
const EVENTS_SEEN: usize = 0x38;
const IS_BUSY: u64 = 1 << 3;

const ENTRY: usize = 16;
const ENTRIES: usize = PAGE as usize / ENTRY;
const CYCLE: u32 = 1 << 0;
const NEXT_CYCLE: u32 = 1 << 1;
const REPORTS_SHORT: u32 = 1 << 2;
const REPORTS_END: u32 = 1 << 5;
const DATA_IS_HERE: u32 = 1 << 6;
const FROM_DEVICE: u32 = 1 << 16;

#[derive(Clone, Copy)]
enum Kind {
    Data = 1,
    Setup = 2,
    ControlData = 3,
    ControlEnd = 4,
    Link = 6,
    EnableSlot = 9,
    DisableSlot = 10,
    SetAddress = 11,
    ConfigureEndpoints = 12,
    ResetEndpoint = 14,
    StopEndpoint = 15,
    SetDequeue = 16,
    Nothing = 23,
}

const TRANSFER_DONE: u32 = 32;
const COMMAND_DONE: u32 = 33;
const SUCCESS: u32 = 1;
const CAME_SHORT: u32 = 13;

const CONTROL: usize = 1;
const SETUP_LEN: u32 = 8;
const MOST_DATA: usize = 0x1_0000;
const MOST_MS: u64 = 5000;
const MOST_CONTEXTS: usize = 33;

const BULK_OUT: u32 = 2;
const CONTROL_ENDPOINT: u32 = 4;
const BULK_IN: u32 = 6;
const THREE_TRIES: u32 = 3 << 1;

/// The controller owns an entry when its cycle bit is the one of this turn, which changes each time round.
struct Ring {
    entries: Buffer,
    next: usize,
    cycle: bool,
}

struct Event {
    kind: u32,
    address: u64,
    code: u32,
    rest: u32,
    slot: u8,
    context: usize,
}

pub struct Xhci {
    registers: Shared,
    operations: usize,
    doorbells: usize,
    runtime: usize,
    context: usize,
    version: u16,
    slots: u8,
    ports: usize,
    devices: Buffer,
    commands: Ring,
    events: Ring,
    event_list: Buffer,
    input: Buffer,
    device: Buffer,
    data: Buffer,
    data_at: usize,
    port: usize,
    speed: u32,
    rings: [Option<Ring>; MOST_CONTEXTS],
}

impl Ring {
    fn new() -> Option<Self> {
        Some(Self { entries: Buffer::new(PAGE as usize)?, next: 0, cycle: true })
    }

    fn empty(self) -> Self {
        self.entries.copy_from(0, &[0; PAGE as usize]);
        Self { next: 0, cycle: true, ..self }
    }

    fn address(&self) -> u64 {
        self.entries.address() + (self.next * ENTRY) as u64
    }

    fn start(&self) -> u64 {
        self.address() | u64::from(self.cycle)
    }

    fn write(&self, index: usize, value: u64, status: u32, control: u32) {
        let at = index * ENTRY;
        self.entries.write(at, value as u32);
        self.entries.write(at + 4, (value >> 32) as u32);
        self.entries.write(at + 8, status);
        fence(Release);
        self.entries.write(at + 12, control | if self.cycle { CYCLE } else { 0 });
    }

    fn put(&mut self, kind: Kind, value: u64, status: u32, control: u32) -> u64 {
        let address = self.address();
        self.write(self.next, value, status, (kind as u32) << 10 | control);
        self.next += 1;
        if self.next == ENTRIES - 1 {
            self.write(self.next, self.entries.address(), 0, (Kind::Link as u32) << 10 | NEXT_CYCLE);
            self.next = 0;
            self.cycle = !self.cycle;
        }
        address
    }

    fn take_event(&mut self) -> Option<Event> {
        let at = self.next * ENTRY;
        let control: u32 = self.entries.read(at + 12);
        if (control & CYCLE != 0) != self.cycle {
            return None;
        }
        fence(Acquire);
        let (low, high, status): (u32, u32, u32) =
            (self.entries.read(at), self.entries.read(at + 4), self.entries.read(at + 8));
        self.next = (self.next + 1) % ENTRIES;
        self.cycle ^= self.next == 0;
        Some(Event {
            kind: control >> 10 & 0x3F,
            address: u64::from(high) << 32 | u64::from(low),
            code: status >> 24,
            rest: status & 0xFF_FFFF,
            slot: (control >> 24) as u8,
            context: (control >> 16 & 0x1F) as usize,
        })
    }
}

fn context_of(endpoint: &Endpoint) -> usize {
    usize::from(endpoint.number) * 2 + usize::from(endpoint.is_from_device)
}

impl Xhci {
    fn read(&self, register: usize) -> u32 {
        self.registers.read(self.operations + register)
    }

    fn write(&self, register: usize, value: u32) {
        self.registers.write(self.operations + register, value);
    }

    fn write_address(&self, at: usize, address: u64) {
        self.registers.write(at, address as u32);
        self.registers.write(at + 4, (address >> 32) as u32);
    }

    fn wait_for(&self, register: usize, bits: u32, are_set: bool) -> Option<()> {
        poll(500, || ((self.read(register) & bits != 0) == are_set).then_some(()))
    }

    fn find() -> Option<Self> {
        let device = pci::find_class(CLASS)?;
        device.enable_registers();
        let start = device.memory_64(0)?;
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        let registers = unsafe { Shared::registers(start..start + REGISTERS) };
        let read = |at: usize| registers.read::<u32>(at);
        let [slots, _, _, ports] = read(LIMITS).to_le_bytes();
        let features = read(FEATURES);
        firmware::take_xhci(&registers, features);
        firmware::give_sockets_to_xhci(device);
        let context = if features & HAS_LARGE_CONTEXTS != 0 { 64 } else { 32 };
        let (doorbells, runtime) = ((read(DOORBELLS) & !3) as usize, (read(RUNTIME) & !31) as usize);
        let event_list = Buffer::new(PAGE as usize)?;
        let page = || Buffer::new(PAGE as usize);
        // One entry of a ring cannot cross 64 KiB.
        let data = Buffer::new(2 * MOST_DATA)?;
        let mut host = Self {
            operations: registers.read::<u8>(0).into(),
            version: registers.read(VERSION),
            doorbells,
            runtime,
            context,
            slots: slots.clamp(1, MOST_SLOTS),
            ports: usize::from(ports).min(MOST_PORTS),
            devices: page()?,
            commands: Ring::new()?,
            events: Ring::new()?,
            input: page()?,
            device: page()?,
            data_at: data.address().next_multiple_of(MOST_DATA as u64) as usize - data.address() as usize,
            data,
            port: 0,
            speed: 0,
            rings: [const { None }; MOST_CONTEXTS],
            event_list,
            registers,
        };
        host.start(device)?;
        if features & CAN_SWITCH_POWER != 0 {
            (0..host.ports).for_each(|index| host.change_port(index, HAS_POWER));
        }
        wait_for_devices(host.ports, |index| host.port(index) & IS_CONNECTED != 0);
        Some(host)
    }

    /// Some controllers keep their own state in memory that they are given, and write to address 0 without it.
    fn give_scratch_memory(&self) -> Option<()> {
        let limits: u32 = self.registers.read(SCRATCH);
        let pages = ((limits >> 21 & 0x1F) << 5 | limits >> 27) as usize;
        if pages == 0 {
            return Some(());
        }
        let list = Buffer::new(pages * 8)?;
        for index in 0..pages {
            list.write(index * 8, Buffer::new(PAGE as usize)?.address());
        }
        self.devices.write(0, list.address());
        log!("[xhci] uses {pages} pages of memory for itself");
        Some(())
    }

    fn port(&self, index: usize) -> u32 {
        self.read(FIRST_PORT + index * PORT)
    }

    fn change_port(&self, index: usize, set: u32) {
        self.write(FIRST_PORT + index * PORT, self.port(index) & !(CHANGES | IS_ENABLED) | set);
    }

    fn start(&mut self, device: pci::Device) -> Option<()> {
        self.wait_for(STATUS, IS_NOT_READY, false)?;
        self.write(COMMAND, self.read(COMMAND) & !RUNS);
        self.wait_for(STATUS, IS_HALTED, true)?;
        self.write(COMMAND, self.read(COMMAND) | RESETS);
        // Intel's controllers hang the machine when a register is read right after this.
        sleep_ms(2);
        self.wait_for(COMMAND, RESETS, false)?;
        self.wait_for(STATUS, IS_NOT_READY, false)?;
        device.let_it_use_memory();

        self.write(SLOTS, self.read(SLOTS) & !0xFF | u32::from(self.slots));
        self.give_scratch_memory()?;
        self.write_address(self.operations + DEVICE_LIST, self.devices.address());
        self.write_address(self.operations + COMMAND_RING, self.commands.start());
        self.event_list.write(0, self.events.entries.address());
        self.event_list.write(8, ENTRIES as u64);
        self.registers.write(self.runtime + EVENT_LIST_SIZE, 1u32);
        self.write_address(self.runtime + EVENTS_SEEN, self.events.address());
        self.write_address(self.runtime + EVENT_LIST, self.event_list.address());
        self.write(COMMAND, self.read(COMMAND) | RUNS);
        self.wait_for(STATUS, IS_HALTED, false)?;
        self.command(Kind::Nothing, 0, 0)?;
        Some(())
    }

    fn data_address(&self) -> u64 {
        self.data.address() + self.data_at as u64
    }

    fn ring_doorbell(&self, slot: u8, context: usize) {
        fence(Release);
        self.registers.write(self.doorbells + usize::from(slot) * 4, context as u32);
    }

    fn wait_for_event(&mut self, is_wanted: impl Fn(&Event) -> bool) -> Option<Event> {
        wait(MOST_MS, || {
            if self.read(STATUS) & HAS_HOST_ERROR != 0 {
                return Some(None);
            }
            let event = self.events.take_event()?;
            self.write_address(self.runtime + EVENTS_SEEN, self.events.address() | IS_BUSY);
            is_wanted(&event).then_some(Some(event))
        })?
    }

    fn command(&mut self, kind: Kind, value: u64, control: u32) -> Option<Event> {
        let address = self.commands.put(kind, value, 0, control);
        self.ring_doorbell(0, 0);
        self.wait_for_event(|event| event.kind == COMMAND_DONE && event.address == address)
            .filter(|event| event.code == SUCCESS)
    }

    fn reset_port(&mut self, index: usize) -> bool {
        if self.port(index) & IS_CONNECTED == 0 {
            return false;
        }
        self.change_port(index, RESETS_PORT);
        self.wait_for(FIRST_PORT + index * PORT, HAS_RESET, true);
        self.change_port(index, self.port(index) & CHANGES);
        sleep_ms(10);
        let state = self.port(index);
        (self.port, self.speed) = (index, state >> 10 & 0x0F);
        state & (IS_CONNECTED | IS_ENABLED) == IS_CONNECTED | IS_ENABLED
    }

    fn leave(&mut self, target: Target) {
        if self.command(Kind::DisableSlot, 0, u32::from(target.address) << 24).is_some() {
            self.devices.write(usize::from(target.address) * 8, 0u64);
        }
    }

    fn empty_ring(&mut self, context: usize) -> Option<Ring> {
        self.rings[context].take().or_else(Ring::new).map(Ring::empty)
    }

    fn write_context(&self, index: usize, words: &[u32]) {
        words.iter().enumerate().for_each(|(word, &value)| self.input.write(index * self.context + word * 4, value));
    }

    /// The first context says which of the others count, and each of those is one place further than its number.
    fn fill_input(&self, last: usize, used: u32) {
        self.input.copy_from(0, &[0; PAGE as usize]);
        self.write_context(0, &[0, 1 | used]);
        self.write_context(1, &[self.speed << 20 | (last as u32) << 27, (self.port as u32 + 1) << 16]);
    }

    fn fill_endpoint(&self, context: usize, kind: u32, [max_packet, burst]: [u16; 2], ring: &Ring) {
        let start = ring.start();
        let [max_packet, burst] = [max_packet, burst].map(u32::from);
        self.write_context(
            context + 1,
            &[
                0,
                kind << 3 | THREE_TRIES | burst << 8 | max_packet << 16,
                start as u32,
                (start >> 32) as u32,
                max_packet,
            ],
        );
    }

    /// One of the first two commands fails, depending on whether the endpoint halted by itself. Then it moves past what was
    /// given up, so nothing arrives late.
    fn take_back(&mut self, slot: u8, context: usize) {
        let place = u32::from(slot) << 24 | (context as u32) << 16;
        self.command(Kind::ResetEndpoint, 0, place);
        self.command(Kind::StopEndpoint, 0, place);
        let start = self.rings[context].as_ref().map_or(0, Ring::start);
        self.command(Kind::SetDequeue, start, place);
    }

    fn finish(&mut self, slot: u8, context: usize, last: u64) -> Option<u32> {
        self.ring_doorbell(slot, context);
        let has_moved = |event: &Event| [SUCCESS, CAME_SHORT].contains(&event.code);
        let event = self.wait_for_event(|event| {
            let is_own = (event.kind, event.slot, event.context) == (TRANSFER_DONE, slot, context);
            is_own && (event.address == last || !has_moved(event))
        });
        let result = event.filter(has_moved).map(|event| event.rest);
        if result.is_none() {
            self.take_back(slot, context);
        }
        result
    }
}

impl Host for Xhci {
    const MOST_DATA: usize = MOST_DATA;

    fn control(&mut self, target: Target, setup: &Setup, data: Data) -> Option<()> {
        if let Data::ToDevice(data) = data {
            self.data.copy_from(self.data_at, data);
        }
        let (len, is_from_device) = (data.len(), data.is_from_device());
        let data_address = self.data_address();
        let ring = self.rings[CONTROL].as_mut()?;
        let kind_of_data = match (len, is_from_device) {
            (0, _) => 0,
            (_, false) => 2 << 16,
            (_, true) => 3 << 16,
        };
        ring.put(Kind::Setup, u64::from_le_bytes(*setup), SETUP_LEN, DATA_IS_HERE | kind_of_data);
        if len != 0 {
            ring.put(Kind::ControlData, data_address, len as u32, if is_from_device { FROM_DEVICE } else { 0 });
        }
        let direction = if is_from_device { 0 } else { FROM_DEVICE };
        let last = ring.put(Kind::ControlEnd, 0, 0, direction | REPORTS_END);
        self.finish(target.address, CONTROL, last)?;
        if let Data::FromDevice(out) = data {
            self.data.copy_to(self.data_at, out);
        }
        Some(())
    }

    fn bulk(&mut self, target: Target, endpoint: &mut Endpoint, data: Data) -> Option<usize> {
        let len = data.len();
        if len > MOST_DATA {
            return None;
        }
        if let Data::ToDevice(data) = data {
            self.data.copy_from(self.data_at, data);
        }
        let (address, context) = (self.data_address(), context_of(endpoint));
        let ring = self.rings[context].as_mut()?;
        let last = ring.put(Kind::Data, address, len as u32, REPORTS_SHORT | REPORTS_END);
        let missing = self.finish(target.address, context, last)?;
        let moved = len.saturating_sub(missing as usize);
        if let Data::FromDevice(out) = data {
            self.data.copy_to(self.data_at, &mut out[..moved]);
        }
        Some(moved)
    }

    /// The controller gives out the addresses itself. The number of its slot stands for the device here.
    fn attach(&mut self, _: u8) -> Option<Target> {
        const SUPER_SPEED: u32 = 4;
        const LOW_SPEED: u32 = 2;
        let slot = self.command(Kind::EnableSlot, 0, 0)?.slot;
        if slot == 0 || slot > self.slots {
            return None;
        }
        let max_packet = match self.speed {
            SUPER_SPEED.. => 512,
            LOW_SPEED => 8,
            _ => 64,
        };
        let ring = self.empty_ring(CONTROL)?;
        self.device.copy_from(0, &[0; PAGE as usize]);
        self.devices.write(usize::from(slot) * 8, self.device.address());
        self.fill_input(CONTROL, 1 << CONTROL);
        self.fill_endpoint(CONTROL, CONTROL_ENDPOINT, [max_packet, 0], &ring);
        self.rings[CONTROL] = Some(ring);
        self.command(Kind::SetAddress, self.input.address(), u32::from(slot) << 24)?;
        Some(Target { address: slot, max_packet })
    }

    fn open(&mut self, target: Target, endpoints: &[Endpoint]) -> Option<()> {
        let last = endpoints.iter().map(context_of).max()?;
        let used = endpoints.iter().fold(0, |used, endpoint| used | 1 << context_of(endpoint));
        self.fill_input(last, used);
        for endpoint in endpoints {
            let context = context_of(endpoint);
            let ring = self.empty_ring(context)?;
            let kind = if endpoint.is_from_device { BULK_IN } else { BULK_OUT };
            self.fill_endpoint(context, kind, [endpoint.max_packet, endpoint.burst.into()], &ring);
            self.rings[context] = Some(ring);
        }
        self.command(Kind::ConfigureEndpoints, self.input.address(), u32::from(target.address) << 24)?;
        Some(())
    }
}

struct Device {
    port: usize,
    speed: u32,
    found: Option<Found>,
}

static DEVICE: TaskLock<Option<Device>> = TaskLock::new(None);

/// A laptop has a camera and more on the same controller, so the first device need not be the disk.
fn find_disk(host: &mut Xhci) -> Option<Device> {
    let mut last = None;
    for port in 0..host.ports {
        if !host.reset_port(port) {
            continue;
        }
        let found = Found::read(host, 0);
        let is_disk = found.as_ref().is_some_and(|found| found.interface(|class| class == DISK).is_some());
        let device = Device { port, speed: host.speed, found };
        if is_disk {
            return Some(device);
        }
        match &device.found {
            Some(found) => {
                log!("[xhci] port {}: {found} is no disk", port + 1);
                host.leave(found.target);
            }
            None => log!("[xhci] port {}: a device does not answer", port + 1),
        }
        last = Some(device);
    }
    last
}

pub fn start() -> Option<()> {
    let mut host = Xhci::find()?;
    let device = find_disk(&mut host);
    *XHCI.host.lock() = Some(host);
    let mut place = DEVICE.lock();
    *place = device;
    XHCI.open_disk(place.as_ref()?.found.as_ref()?)
}

pub fn self_test(can_write: bool) {
    let limits = XHCI.host.lock().as_ref().map(|host| (host.version, host.slots, host.ports));
    let Some((version, slots, ports)) = limits else {
        return log!(
            "[xhci] no xHCI (USB 3.0) controller found (none attached; UHCI + EHCI + their devices intact).\n"
        );
    };
    let [minor, major] = version.to_le_bytes();
    log!("[ ok ] xHCI HC up: USB 3.0 host, HCIVERSION={major:x}.{minor:02x}, MaxSlots={slots} MaxPorts={ports}");
    let device = DEVICE.lock();
    let Some(Device { port, speed, found }) = device.as_ref() else {
        return log!("[xhci] command + event rings up but no device on any root port\n");
    };
    log!("[ ok ] xHCI root-port {} reset + detected a device (speed={speed}).", port + 1);
    let Some(found) = found else {
        return log!("[xhci] device present on port {} but enumeration did not complete.\n", port + 1);
    };
    log!("[ ok ] xHCI command/event rings working: ENABLE SLOT got slot id {}.", found.target.address);
    log!("[ ok ] xHCI enumerated device over control transfers: {found}");
    if XHCI.check_disk(can_write).is_none() {
        log!("[xhci] the device is no disk, or its READ CAPACITY failed\n");
    }
}
