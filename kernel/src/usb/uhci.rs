use core::ffi::c_int;

use capi::export;
use usb::Data;
use usb::descriptor::Endpoint;
use usb::mass_storage::MOST_DATA;
use usb::request::Setup;

use super::{Found, Host, Target, UHCI};
use crate::lock::TaskLock;
use crate::log;
use crate::memory::PAGE;
use crate::pci;
use crate::port::Port;
use crate::shared::Buffer;
use crate::task::sleep_ms;
use crate::timer::poll;

const INTEL: u16 = 0x8086;
const PIIX3_USB: u16 = 0x7020;
const PORTS_BAR: u8 = 4;
const LEGACY_SUPPORT: u8 = 0xC0;
const NO_KEYBOARD_EMULATION: u16 = 0x8F00;

const COMMAND: u16 = 0x00;
const STATUS: u16 = 0x02;
const INTERRUPTS: u16 = 0x04;
const FRAME: u16 = 0x06;
const FRAME_LIST: u16 = 0x08;
const FRAME_LENGTH: u16 = 0x0C;
const FIRST_PORT: u16 = 0x10;
const PORTS: usize = 2;

const RUNS_CONFIGURED: u16 = 0x0081;
const RESETS_HOST: u16 = 0x0002;
const RESETS_BUS: u16 = 0x0004;
const USUAL_FRAME_LENGTH: u8 = 0x40;

const IS_CONNECTED: u16 = 1 << 0;
const IS_ENABLED: u16 = 1 << 2;
const RESETS_PORT: u16 = 1 << 9;

const ENDS: u32 = 1;
const IS_QUEUE: u32 = 2;
const THEN_DOWN: u32 = 4;

const LINK: usize = 0;
const FIRST: usize = 4;
const PACKETS: usize = 0x20;
const PACKET: usize = 0x20;
const SETUP: usize = 0x900;
const MOST_PACKETS: usize = (SETUP - PACKETS) / PACKET;
const DATA: usize = PAGE as usize;

const IS_ACTIVE: u32 = 1 << 23;
const HAS_FAILED: u32 = 0x76 << 16;
const THREE_TRIES: u32 = 3 << 27;
const STOPS_WHEN_SHORT: u32 = 1 << 29;
const LENGTH: u32 = 0x7FF;

const IS_SETUP: u32 = 0x2D;
const FROM_DEVICE: u32 = 0x69;
const TO_DEVICE: u32 = 0xE1;

const MOST_MS_CONTROL: u64 = 500;
const MOST_MS_BULK: u64 = 5000;

struct Packet {
    kind: u32,
    endpoint: u8,
    toggle: bool,
    at: usize,
    len: usize,
}

/// A queue head, its packets and their data in one buffer, which the controller walks through once per frame.
struct Queue {
    memory: Buffer,
}

impl Queue {
    fn new() -> Option<Self> {
        let memory = Buffer::new(DATA + MOST_DATA)?;
        memory.write(LINK, ENDS);
        memory.write(FIRST, ENDS);
        memory.is_below_4_gib().then_some(Self { memory })
    }

    fn address(&self, at: usize) -> u32 {
        self.memory.address() as u32 + at as u32
    }

    fn fill(&self, address: u8, packets: impl Iterator<Item = Packet>) -> Option<usize> {
        let mut count = 0;
        for packet in packets {
            if count == MOST_PACKETS {
                return None;
            }
            let at = PACKETS + count * PACKET;
            let len = (packet.len as u32).wrapping_sub(1) & LENGTH;
            let token = packet.kind | u32::from(address) << 8 | u32::from(packet.endpoint) << 15;
            let short = if packet.kind == FROM_DEVICE { STOPS_WHEN_SHORT } else { 0 };
            self.memory.write(at, self.address(at + PACKET) | THEN_DOWN);
            self.memory.write(at + 4, IS_ACTIVE | THREE_TRIES | short);
            self.memory.write(at + 8, token | u32::from(packet.toggle) << 19 | len << 21);
            self.memory.write(at + 12, self.address(packet.at));
            count += 1;
        }
        self.memory.write(PACKETS + count.checked_sub(1)? * PACKET, ENDS);
        Some(count)
    }

    /// The packets that are done and their bytes, once all are done, one came short or one failed.
    fn progress(&self, count: usize) -> Option<Option<(usize, usize)>> {
        let mut bytes = 0;
        for index in 0..count {
            let at = PACKETS + index * PACKET;
            let status: u32 = self.memory.read(at + 4);
            if status & IS_ACTIVE != 0 {
                return None;
            }
            if status & HAS_FAILED != 0 {
                return Some(None);
            }
            let moved = status.wrapping_add(1) & LENGTH;
            bytes += moved as usize;
            if moved < (self.memory.read::<u32>(at + 8) >> 21).wrapping_add(1) & LENGTH {
                return Some(Some((index + 1, bytes)));
            }
        }
        // The controller moves the queue on after it marked the last packet, and would undo a new start until then.
        (self.memory.read::<u32>(FIRST) & ENDS != 0).then_some(Some((count, bytes)))
    }

    fn start(&self) {
        self.memory.write(FIRST, self.address(PACKETS));
    }

    fn run(&self, address: u8, packets: impl Iterator<Item = Packet>, most_ms: u64) -> Option<(usize, usize)> {
        let count = self.fill(address, packets)?;
        self.start();
        let result = poll(most_ms, || self.progress(count));
        self.memory.write(FIRST, ENDS);
        if result.is_none() {
            // The controller finishes its frame of 1 ms with the packets it already holds.
            sleep_ms(10);
        }
        result?
    }
}

/// A queue that always waits for the next report of a pointer or keyboard, so asking for one never takes time.
pub struct Reports {
    queue: Queue,
    address: u8,
    endpoint: Endpoint,
}

impl Reports {
    const LEN: usize = 8;

    fn new(queue: Queue, target: Target, endpoint: Endpoint) -> Self {
        let mut reports = Self { queue, address: target.address, endpoint };
        reports.wait();
        reports
    }

    fn wait(&mut self) {
        let Endpoint { number, max_packet, toggle, .. } = self.endpoint;
        let packet =
            Packet { kind: FROM_DEVICE, endpoint: number, toggle, at: DATA, len: usize::from(max_packet.max(1)) };
        self.queue.fill(self.address, core::iter::once(packet));
        self.queue.start();
    }

    pub fn next(&mut self) -> Option<([u8; Self::LEN], usize)> {
        let result = self.queue.progress(1)?;
        let mut report = [0; Self::LEN];
        let report = result.map(|(_, len)| {
            self.queue.memory.copy_to(DATA, &mut report);
            self.endpoint.toggle = !self.endpoint.toggle;
            (report, len)
        });
        self.wait();
        report
    }
}

pub struct Uhci {
    ports: u16,
    _frames: Buffer,
    transfers: Queue,
    for_reports: [Option<Queue>; PORTS],
}

impl Uhci {
    fn port<T>(ports: u16, register: u16) -> Port<T> {
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        unsafe { Port::new(ports + register) }
    }

    fn find() -> Option<Self> {
        let device = pci::find(INTEL, PIIX3_USB)?;
        device.enable_ports_and_memory();
        device.write_u16(LEGACY_SUPPORT, NO_KEYBOARD_EMULATION);
        let ports = device.ports(PORTS_BAR);
        let command = Self::port::<u16>(ports, COMMAND);
        command.write(RESETS_BUS);
        sleep_ms(20);
        command.write(0);
        command.write(RESETS_HOST);
        poll(100, || (command.read() & RESETS_HOST == 0).then_some(()))?;
        Self::port::<u16>(ports, INTERRUPTS).write(0);

        let frames = Buffer::new(PAGE as usize)?;
        let (first, second, transfers) = (Queue::new()?, Queue::new()?, Queue::new()?);
        if !frames.is_below_4_gib() {
            return None;
        }
        first.memory.write(LINK, second.address(0) | IS_QUEUE);
        second.memory.write(LINK, transfers.address(0) | IS_QUEUE);
        (0..frames.len()).step_by(4).for_each(|at| frames.write(at, first.address(0) | IS_QUEUE));
        Self::port::<u32>(ports, FRAME_LIST).write(frames.address() as u32);
        Self::port::<u16>(ports, FRAME).write(0);
        Self::port::<u8>(ports, FRAME_LENGTH).write(USUAL_FRAME_LENGTH);
        Self::port::<u16>(ports, STATUS).write(u16::MAX);
        command.write(RUNS_CONFIGURED);
        Some(Self { ports, _frames: frames, transfers, for_reports: [Some(first), Some(second)] })
    }

    fn reset_port(&self, index: usize) -> bool {
        let port = Self::port::<u16>(self.ports, FIRST_PORT + index as u16 * 2);
        if port.read() & IS_CONNECTED == 0 {
            return false;
        }
        port.write(port.read() | RESETS_PORT);
        sleep_ms(60);
        port.write(port.read() & !RESETS_PORT);
        sleep_ms(10);
        port.write(port.read() | IS_ENABLED);
        sleep_ms(30);
        port.read() & IS_ENABLED != 0
    }

    pub fn reports(&mut self, target: Target, endpoint: Endpoint) -> Option<Reports> {
        let queue = self.for_reports.iter_mut().find_map(Option::take)?;
        Some(Reports::new(queue, target, endpoint))
    }
}

fn parts(len: usize, most: u16) -> impl Iterator<Item = (usize, usize)> {
    let most = usize::from(most.max(1));
    (0..len.div_ceil(most)).map(move |index| (index * most, most.min(len - index * most)))
}

impl Host for Uhci {
    fn control(&mut self, target: Target, setup: &Setup, data: Data) -> Option<()> {
        let queue = &self.transfers;
        let kind = if data.is_from_device() { FROM_DEVICE } else { TO_DEVICE };
        if let Data::ToDevice(data) = data {
            queue.memory.copy_from(DATA, data);
        }
        queue.memory.copy_from(SETUP, setup);
        let start = Packet { kind: IS_SETUP, endpoint: 0, toggle: false, at: SETUP, len: setup.len() };
        let mut toggle = false;
        let packets = parts(data.len(), target.max_packet).map(|(at, len)| {
            toggle = !toggle;
            Packet { kind, endpoint: 0, toggle, at: DATA + at, len }
        });
        queue.run(target.address, core::iter::once(start).chain(packets), MOST_MS_CONTROL)?;
        let answer = if data.is_from_device() { TO_DEVICE } else { FROM_DEVICE };
        let end = Packet { kind: answer, endpoint: 0, toggle: true, at: DATA, len: 0 };
        if let Data::FromDevice(out) = data {
            queue.memory.copy_to(DATA, out);
        }
        queue.run(target.address, core::iter::once(end), MOST_MS_CONTROL)?;
        Some(())
    }

    fn bulk(&mut self, target: Target, endpoint: &mut Endpoint, data: Data) -> Option<usize> {
        let queue = &self.transfers;
        let kind = if data.is_from_device() { FROM_DEVICE } else { TO_DEVICE };
        if data.len() > MOST_DATA {
            return None;
        }
        if let Data::ToDevice(data) = data {
            queue.memory.copy_from(DATA, data);
        }
        let mut toggle = endpoint.toggle;
        let packets = parts(data.len(), endpoint.max_packet).map(|(at, len)| {
            let packet = Packet { kind, endpoint: endpoint.number, toggle, at: DATA + at, len };
            toggle = !toggle;
            packet
        });
        let (count, moved) = queue.run(target.address, packets, MOST_MS_BULK)?;
        endpoint.toggle ^= count % 2 != 0;
        if let Data::FromDevice(out) = data {
            queue.memory.copy_to(DATA, &mut out[..moved]);
        }
        Some(moved)
    }
}

static FOUND: TaskLock<[Option<Found>; PORTS]> = TaskLock::new([None, None]);

fn find_devices() -> Option<()> {
    let mut place = UHCI.host.lock();
    if place.is_some() {
        return Some(());
    }
    let Some(mut host) = Uhci::find() else {
        log!("[usb] no UHCI controller");
        return None;
    };
    *FOUND.lock() = core::array::from_fn(|port| {
        let is_there = host.reset_port(port);
        is_there.then(|| Found::read(&mut host, port as u8 + 1)).flatten()
    });
    *place = Some(host);
    Some(())
}

/// Each device goes to the first driver that can use it.
pub(super) fn first_device<T>(mut use_device: impl FnMut(&Found) -> Option<T>) -> Option<T> {
    find_devices()?;
    let mut found = FOUND.lock();
    found.iter_mut().find_map(|place| {
        let result = place.as_ref().and_then(&mut use_device);
        if result.is_some() {
            *place = None;
        }
        result
    })
}

export! {
    fn usb_storage_init() -> c_int { if first_device(|found| UHCI.open_disk(found)).is_some() { 0 } else { -1 } }
    fn usb_storage_selftest() {
        if UHCI.check_disk().is_none() {
            log!("[usb-storage] no USB mass-storage device found (none attached; USB tablet + legacy ATA boot intact).\n");
        }
    }
}
