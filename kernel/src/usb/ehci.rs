pub mod camera;
mod hub;
mod stream;

use alloc::vec::Vec;
use core::sync::atomic::{Ordering::*, fence};

use usb::Data;
use usb::descriptor::Endpoint;
use usb::request::Setup;

use super::{EHCI, Found, Host, Target, firmware, wait, wait_for_devices};
use crate::lock::TaskLock;
use crate::log;
use crate::memory::PAGE;
use crate::pci;
use crate::shared::{Buffer, Shared};
use crate::task::sleep_ms;
use crate::timer::poll;

pub(super) const CLASS: [u8; 3] = [0x0C, 0x03, 0x20];
const REGISTERS: u64 = 0x2000;

const VERSION: usize = 0x02;
const PARAMETERS: usize = 0x04;
const CAN_SWITCH_POWER: u32 = 1 << 4;
const FEATURES: usize = 0x08;

const COMMAND: usize = 0x00;
const STATUS: usize = 0x04;
const INTERRUPTS: usize = 0x08;
const HIGH_ADDRESS: usize = 0x10;
const LIST: usize = 0x18;
const TAKES_PORTS: usize = 0x40;
const FIRST_PORT: usize = 0x44;

const RUNS: u32 = 1 << 0;
const RESETS: u32 = 1 << 1;
const USES_LIST: u32 = 1 << 5;
const ASKS_FOR_ADVANCE: u32 = 1 << 6;
const HAS_ADVANCED: u32 = 1 << 5;
const IS_HALTED: u32 = 1 << 12;

const IS_CONNECTED: u32 = 1 << 0;
const IS_ENABLED: u32 = 1 << 2;
const CLEARED_BY_WRITING_1: u32 = 1 << 1 | 1 << 3 | 1 << 5;
const RESETS_PORT: u32 = 1 << 8;
const HAS_POWER: u32 = 1 << 12;
const LINE_STATE: u32 = 3 << 10;
const IS_LOW_SPEED: u32 = 1 << 10;
const BELONGS_TO_COMPANION: u32 = 1 << 13;

const HEAD: usize = 0x000;
const QUEUE: usize = 0x080;
const TRANSFERS: usize = 0x100;
const TRANSFER: usize = 0x40;
const ENDS: u32 = 1;
const IS_QUEUE: u32 = 2;

const LINK: usize = 0x00;
const ENDPOINT: usize = 0x04;
const PER_FRAME: usize = 0x08;
const CURRENT: usize = 0x0C;
const NEXT: usize = 0x10;
const NEXT_IF_SHORT: usize = 0x14;
const TOKEN: usize = 0x18;

const HIGH_SPEED: u32 = 2 << 12;
const TOGGLE_FROM_TRANSFER: u32 = 1 << 14;
const IS_HEAD: u32 = 1 << 15;
const ONE_PACKET_PER_TURN: u32 = 1 << 30;

const IS_ACTIVE: u32 = 1 << 7;
const HAS_STOPPED: u32 = 1 << 6;
const HAS_FAILED: u32 = 0x78;
const THREE_TRIES: u32 = 3 << 10;
const TO_DEVICE: u32 = 0;
const FROM_DEVICE: u32 = 1 << 8;
const IS_SETUP: u32 = 2 << 8;
const LENGTH: u32 = 0x7FFF;

const SETUP: usize = 0;
const DATA: usize = PAGE as usize;
const PAGES_EACH: u32 = 4;
const MOST_DATA: usize = PAGES_EACH as usize * PAGE as usize;
const MOST_MS: u64 = 5000;

struct Part {
    kind: u32,
    toggle: bool,
    at: usize,
    len: usize,
}

pub struct Ehci {
    registers: Shared,
    operations: usize,
    schedule: Buffer,
    data: Buffer,
    version: u16,
    ports: usize,
}

impl Ehci {
    fn read(&self, register: usize) -> u32 {
        self.registers.read(self.operations + register)
    }

    fn write(&self, register: usize, value: u32) {
        self.registers.write(self.operations + register, value);
    }

    fn wait_for(&self, register: usize, bits: u32, are_set: bool, most_ms: u64) -> Option<()> {
        poll(most_ms, || ((self.read(register) & bits != 0) == are_set).then_some(()))
    }

    fn address(&self, at: usize) -> u32 {
        self.schedule.address() as u32 + at as u32
    }

    fn find() -> Option<Self> {
        let device = pci::find_class(CLASS)?;
        device.enable_registers();
        let start = device.memory_64(0)?;
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        let registers = unsafe { Shared::registers(start..start + REGISTERS) };
        let operations = usize::from(registers.read::<u8>(0));
        let (version, parameters): (u16, u32) = (registers.read(VERSION), registers.read(PARAMETERS));
        if operations < 8 {
            return None;
        }
        firmware::take_ehci(device, registers.read::<u32>(FEATURES).to_le_bytes()[1]);
        let (schedule, data) = (Buffer::new(PAGE as usize)?, Buffer::new(DATA + MOST_DATA)?);
        let ports = (parameters & 0x0F).max(1) as usize;
        let host = Self { registers, operations, schedule, data, version, ports };
        host.start(device)?;
        if parameters & CAN_SWITCH_POWER != 0 {
            (0..ports).for_each(|index| host.change_port(index, 0, HAS_POWER));
        }
        wait_for_devices(ports, |index| host.read(FIRST_PORT + index * 4) & IS_CONNECTED != 0);
        Some(host)
    }

    fn change_port(&self, index: usize, clear: u32, set: u32) {
        let port = FIRST_PORT + index * 4;
        self.write(port, self.read(port) & !(CLEARED_BY_WRITING_1 | clear) | set);
    }

    fn start(&self, device: pci::Device) -> Option<()> {
        if !self.schedule.is_below_4_gib() || !self.data.is_below_4_gib() {
            return None;
        }
        self.write(COMMAND, self.read(COMMAND) & !RUNS);
        self.wait_for(STATUS, IS_HALTED, true, 200)?;
        self.write(COMMAND, self.read(COMMAND) | RESETS);
        self.wait_for(COMMAND, RESETS, false, 500)?;
        device.let_it_use_memory();
        self.write(INTERRUPTS, 0);
        self.write(HIGH_ADDRESS, 0);
        for (queue, next, endpoint) in [(HEAD, QUEUE, IS_HEAD), (QUEUE, HEAD, 0)] {
            self.schedule.write(queue + LINK, self.address(next) | IS_QUEUE);
            self.schedule.write(queue + ENDPOINT, endpoint);
            self.schedule.write(queue + PER_FRAME, ONE_PACKET_PER_TURN);
            [CURRENT, NEXT, NEXT_IF_SHORT].into_iter().for_each(|at| self.schedule.write(queue + at, ENDS));
            self.schedule.write(queue + TOKEN, HAS_STOPPED);
        }
        fence(Release);
        self.write(LIST, self.address(HEAD));
        self.write(COMMAND, self.read(COMMAND) | USES_LIST | RUNS);
        self.wait_for(STATUS, IS_HALTED, false, 200)?;
        self.write(TAKES_PORTS, 1);
        sleep_ms(10);
        Some(())
    }

    fn reset_port(&self, index: usize) -> bool {
        let port = FIRST_PORT + index * 4;
        let change = |clear: u32, set: u32| self.change_port(index, clear, set);
        let state = self.read(port);
        if state & IS_CONNECTED == 0 {
            return false;
        }
        if state & LINE_STATE == IS_LOW_SPEED {
            change(0, BELONGS_TO_COMPANION);
            return false;
        }
        change(IS_ENABLED, RESETS_PORT);
        sleep_ms(60);
        change(RESETS_PORT, 0);
        self.wait_for(port, RESETS_PORT, false, 200);
        sleep_ms(10);
        let is_high_speed = self.read(port) & IS_ENABLED != 0;
        if !is_high_speed {
            change(0, BELONGS_TO_COMPANION);
        }
        is_high_speed
    }

    /// Takes the queue off the list and waits until the controller has let go of it, so nothing arrives late.
    fn take_back(&self) {
        self.schedule.write(HEAD + LINK, self.address(HEAD) | IS_QUEUE);
        self.write(STATUS, HAS_ADVANCED);
        self.write(COMMAND, self.read(COMMAND) | ASKS_FOR_ADVANCE);
        self.wait_for(STATUS, HAS_ADVANCED, true, 100);
        // Some controllers do not go on with the list before this is confirmed.
        self.write(STATUS, HAS_ADVANCED);
        self.schedule.write(QUEUE + NEXT, ENDS);
        self.schedule.write(QUEUE + TOKEN, HAS_STOPPED);
        fence(Release);
        self.schedule.write(HEAD + LINK, self.address(QUEUE) | IS_QUEUE);
    }

    fn run(&self, target: Target, endpoint: u8, parts: &[Part]) -> Option<usize> {
        for (index, part) in parts.iter().enumerate() {
            let at = TRANSFERS + index * TRANSFER;
            let next = if index + 1 < parts.len() { self.address(at + TRANSFER) } else { ENDS };
            let token = IS_ACTIVE | THREE_TRIES | part.kind | (part.len as u32) << 16 | u32::from(part.toggle) << 31;
            let data = self.data.address() as u32 + part.at as u32;
            let pages = (1..PAGES_EACH).map(|page| (data & !(PAGE as u32 - 1)) + page * PAGE as u32);
            for (word, value) in [next, ENDS, token, data].into_iter().chain(pages).enumerate() {
                self.schedule.write(at + word * 4, value);
            }
        }
        let packet = u32::from(target.max_packet) << 16;
        let place = u32::from(target.address) | u32::from(endpoint) << 8;
        self.schedule.write(QUEUE + ENDPOINT, place | HIGH_SPEED | TOGGLE_FROM_TRANSFER | packet);
        self.schedule.write(QUEUE + CURRENT, ENDS);
        self.schedule.write(QUEUE + NEXT_IF_SHORT, ENDS);
        self.schedule.write(QUEUE + TOKEN, 0u32);
        fence(Release);
        self.schedule.write(QUEUE + NEXT, self.address(TRANSFERS));

        let token = |index: usize| self.schedule.read::<u32>(TRANSFERS + index * TRANSFER + 8);
        let last = parts.len() - 1;
        let result = wait(MOST_MS, || {
            let has_failed = (0..=last).any(|index| token(index) & HAS_FAILED != 0);
            if has_failed || self.read(STATUS) & IS_HALTED != 0 {
                return Some(None);
            }
            (token(last) & IS_ACTIVE == 0).then(|| Some((token(last) >> 16 & LENGTH) as usize))
        });
        let Some(Some(missing)) = result else {
            self.take_back();
            return None;
        };
        Some(parts[last].len.saturating_sub(missing))
    }
}

impl Host for Ehci {
    const MOST_DATA: usize = MOST_DATA;

    fn control(&mut self, target: Target, setup: &Setup, data: Data) -> Option<()> {
        let (len, is_from_device) = (data.len(), data.is_from_device());
        if let Data::ToDevice(data) = data {
            self.data.copy_from(DATA, data);
        }
        self.data.copy_from(SETUP, setup);
        let (kind, answer) = if is_from_device { (FROM_DEVICE, TO_DEVICE) } else { (TO_DEVICE, FROM_DEVICE) };
        let start = Part { kind: IS_SETUP, toggle: false, at: SETUP, len: setup.len() };
        let middle = Part { kind, toggle: true, at: DATA, len };
        let end = Part { kind: answer, toggle: true, at: DATA, len: 0 };
        if len == 0 {
            self.run(target, 0, &[start, end])?;
        } else {
            self.run(target, 0, &[start, middle, end])?;
        }
        if let Data::FromDevice(out) = data {
            self.data.copy_to(DATA, out);
        }
        Some(())
    }

    fn bulk(&mut self, target: Target, endpoint: &mut Endpoint, data: Data) -> Option<usize> {
        let len = data.len();
        if len > MOST_DATA {
            return None;
        }
        if let Data::ToDevice(data) = data {
            self.data.copy_from(DATA, data);
        }
        let kind = if data.is_from_device() { FROM_DEVICE } else { TO_DEVICE };
        let part = Part { kind, toggle: endpoint.toggle, at: DATA, len };
        let max_packet = endpoint.max_packet.max(1);
        let moved = self.run(Target { max_packet, ..target }, endpoint.number, &[part])?;
        let packets = moved.div_ceil(max_packet.into()).max(1);
        endpoint.toggle ^= packets % 2 != 0;
        if let Data::FromDevice(out) = data {
            self.data.copy_to(DATA, &mut out[..moved]);
        }
        Some(moved)
    }
}

struct Device {
    port: usize,
    found: Option<Found>,
    behind: Vec<(u8, Found)>,
}

static DEVICE: TaskLock<Option<Device>> = TaskLock::new(None);

pub fn start() -> Option<()> {
    let mut host = Ehci::find()?;
    let port = (0..host.ports).find(|&port| host.reset_port(port));
    let device = port.map(|port| {
        let found = Found::read(&mut host, 1);
        let hub = found.as_ref().filter(|found| found.class == usb::hub::CLASS);
        let behind = hub.and_then(|hub| hub::find_devices(&mut host, hub, 2)).unwrap_or_default();
        camera::find(&mut host, &behind);
        Device { port, found, behind }
    });
    *EHCI.host.lock() = Some(host);
    let mut place = DEVICE.lock();
    *place = device;
    EHCI.open_disk(place.as_ref()?.found.as_ref()?)
}

pub fn self_test(can_write: bool) {
    let version_and_ports = EHCI.host.lock().as_ref().map(|host| (host.version, host.ports));
    let Some((version, ports)) = version_and_ports else {
        return log!("[ehci] no EHCI (USB 2.0) controller found (none attached; UHCI + its devices intact).\n");
    };
    let [minor, major] = version.to_le_bytes();
    log!("[ ok ] EHCI HC up: USB 2.0 host, HCIVERSION={major:x}.{minor:02x}, N_PORTS={ports}");
    let device = DEVICE.lock();
    let Some(Device { port, found, behind }) = device.as_ref() else {
        return log!("[ehci] no high-speed device on any root port\n");
    };
    log!("[ ok ] EHCI root-port {port} reset + enabled a high-speed device.");
    let Some(found) = found else {
        return log!("[ehci] device present on port {port} but enumeration did not complete.\n");
    };
    log!("[ ok ] EHCI enumerated device over control transfers: {found}");
    for (port, found) in behind {
        log!("[ ok ] EHCI enumerated what is on port {port} of its hub: {found}");
    }
    if EHCI.check_disk(can_write).is_none() && behind.is_empty() {
        log!("[ehci] the device is no disk, or its READ CAPACITY failed\n");
    }
}
