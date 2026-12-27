mod disks;
mod ports;
pub mod programs;
mod ring;
mod slot;

pub use disks::{MOST_DISKS, read, sectors, write};
pub use ports::{Shown, numbers, self_test, shown, start};
pub use slot::LARGEST_REPORT;

use alloc::vec::Vec;
use core::sync::atomic::{Ordering::*, fence};

use super::{MOST_PORTS, firmware, inputs, wait_for_devices};
use crate::cpu::{Registers, msi};
use crate::lock::{Lock, TaskLock};
use crate::memory::PAGE;
use crate::pci;
use crate::shared::{Buffer, Shared};
use crate::task::{self, sleep_ms};
use crate::timer::{self, poll};
use crate::wait::Waiters;
use crate::{cpu, log};
use ring::{ENTRIES, Event, Kind, Ring};
use slot::Slot;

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
const INTERRUPTS: u32 = 1 << 2;
const IS_HALTED: u32 = 1 << 0;
const HAS_HOST_ERROR: u32 = 1 << 2;
const HAS_EVENT: u32 = 1 << 3;
const IS_NOT_READY: u32 = 1 << 11;

const IS_CONNECTED: u32 = 1 << 0;
const IS_ENABLED: u32 = 1 << 1;
const HAS_POWER: u32 = 1 << 9;
const CHANGES: u32 = 0x7F << 17;

const INTERRUPTER: usize = 0x20;
const IS_WAITING: u32 = 1 << 0;
const IS_ON: u32 = 1 << 1;
const INTERRUPT_GAP: usize = 0x24;
const EVENT_LIST_SIZE: usize = 0x28;
const EVENT_LIST: usize = 0x30;
const EVENTS_SEEN: usize = 0x38;
const IS_BUSY: u64 = 1 << 3;

const TRANSFER_DONE: u32 = 32;
const COMMAND_DONE: u32 = 33;
const PORT_CHANGED: u32 = 34;
const MOST_MS: u64 = 5000;
const LOOK_AGAIN_MS: u64 = 100;

pub struct Xhci {
    registers: Shared,
    operations: usize,
    doorbells: usize,
    runtime: usize,
    context: usize,
    version: u16,
    most_slots: u8,
    ports: usize,
    devices: Buffer,
    commands: Ring,
    events: Ring,
    event_list: Buffer,
    waited_command: u64,
    command_result: Option<Event>,
    slots: Vec<Option<Slot>>,
    has_interrupts: bool,
    has_changed_ports: bool,
    changed_hubs: u64,
    waiting: Waiters,
    waiting_for_ports: Waiters,
}

static HOST: Lock<Option<Xhci>> = Lock::new(None);
/// The controller reads what a command changes from here, so there is one command at a time.
static COMMANDS: TaskLock<Option<Commands>> = TaskLock::new(None);

struct Commands {
    input: Buffer,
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

    fn wait_until(&self, register: usize, bits: u32, are_set: bool) -> Option<()> {
        poll(500, || ((self.read(register) & bits != 0) == are_set).then_some(()))
    }

    fn find() -> Option<(Self, pci::Device)> {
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
        let (doorbells, runtime) = ((read(DOORBELLS) & !3) as usize, (read(RUNTIME) & !31) as usize);
        let most_slots = slots.clamp(1, MOST_SLOTS);
        let mut places = Vec::new();
        places.try_reserve_exact(usize::from(most_slots) + 1).ok()?;
        places.resize_with(usize::from(most_slots) + 1, || None);
        let page = || Buffer::new(PAGE as usize);
        let mut host = Self {
            operations: registers.read::<u8>(0).into(),
            version: registers.read(VERSION),
            doorbells,
            runtime,
            context: if features & HAS_LARGE_CONTEXTS != 0 { 64 } else { 32 },
            most_slots,
            ports: usize::from(ports).min(MOST_PORTS),
            devices: page()?,
            commands: Ring::new()?,
            events: Ring::new()?,
            event_list: page()?,
            waited_command: 0,
            command_result: None,
            slots: places,
            has_interrupts: false,
            has_changed_ports: false,
            changed_hubs: 0,
            waiting: Waiters::new(),
            waiting_for_ports: Waiters::new(),
            registers,
        };
        host.start(device)?;
        if features & CAN_SWITCH_POWER != 0 {
            (0..host.ports).for_each(|index| host.change_port(index, HAS_POWER));
        }
        wait_for_devices(host.ports, |index| host.port(index) & IS_CONNECTED != 0);
        Some((host, device))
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
        self.wait_until(STATUS, IS_NOT_READY, false)?;
        self.write(COMMAND, self.read(COMMAND) & !RUNS);
        self.wait_until(STATUS, IS_HALTED, true)?;
        self.write(COMMAND, self.read(COMMAND) | RESETS);
        // Intel's controllers hang the machine when a register is read right after this.
        sleep_ms(2);
        self.wait_until(COMMAND, RESETS, false)?;
        self.wait_until(STATUS, IS_NOT_READY, false)?;
        device.let_it_use_memory();

        self.write(SLOTS, self.read(SLOTS) & !0xFF | u32::from(self.most_slots));
        self.give_scratch_memory()?;
        self.write_address(self.operations + DEVICE_LIST, self.devices.address());
        self.write_address(self.operations + COMMAND_RING, self.commands.start());
        self.event_list.write(0, self.events.first());
        self.event_list.write(8, ENTRIES as u64);
        self.registers.write(self.runtime + EVENT_LIST_SIZE, 1u32);
        self.write_address(self.runtime + EVENTS_SEEN, self.events.address());
        self.write_address(self.runtime + EVENT_LIST, self.event_list.address());
        self.write(COMMAND, self.read(COMMAND) | RUNS);
        self.wait_until(STATUS, IS_HALTED, false)
    }

    /// The gap is short, because each part of a disk command waits for the one before it.
    fn turn_on_interrupts(&mut self, device: pci::Device) {
        const GAP_IN_QUARTERS_OF_A_US: u32 = 40;
        let handler: cpu::Handler = Some(interrupted);
        let vector = msi::connect_only(device, handler).or_else(|| msi::connect(device, 0, handler));
        let Some(vector) = vector else {
            return log!("[xhci] no message interrupt, so it is asked for events");
        };
        self.registers.write(self.runtime + INTERRUPT_GAP, GAP_IN_QUARTERS_OF_A_US);
        self.registers.write(self.runtime + INTERRUPTER, IS_WAITING | IS_ON);
        self.write(COMMAND, self.read(COMMAND) | INTERRUPTS);
        self.has_interrupts = true;
        log!("[xhci] says by message (vector {vector}) that something is done");
    }

    fn ring_doorbell(&self, slot: u8, context: usize) {
        fence(Release);
        self.registers.write(self.doorbells + usize::from(slot) * 4, context as u32);
    }

    fn has_failed(&self) -> bool {
        self.read(STATUS) & HAS_HOST_ERROR != 0
    }

    fn take_events(&mut self) {
        let mut has_any = false;
        while let Some(event) = self.events.take_event() {
            has_any = true;
            match event.kind {
                TRANSFER_DONE => self.finish_transfer(&event),
                COMMAND_DONE if event.address == self.waited_command => self.command_result = Some(event),
                PORT_CHANGED => self.has_changed_ports = true,
                _ => {}
            }
        }
        if !has_any {
            return;
        }
        self.write_address(self.runtime + EVENTS_SEEN, self.events.address() | IS_BUSY);
        self.waiting.wake();
        if self.has_changed_ports || self.changed_hubs != 0 {
            self.waiting_for_ports.wake();
        }
    }
}

unsafe extern "C" fn interrupted(_: *mut Registers) {
    if let Some(host) = HOST.lock().as_mut() {
        host.write(STATUS, HAS_EVENT);
        host.registers.write(host.runtime + INTERRUPTER, IS_WAITING | IS_ON);
        host.take_events();
    }
    inputs::use_reports();
}

fn with<T>(run: impl FnOnce(&mut Xhci) -> T) -> Option<T> {
    HOST.lock().as_mut().map(run)
}

pub fn poll_events() {
    let is_needed = with(|host| {
        let is_needed = !host.has_interrupts;
        if is_needed {
            host.take_events();
        }
        is_needed
    });
    if is_needed == Some(true) {
        inputs::use_reports();
    }
}

fn wait_for<T>(most_ms: u64, mut look: impl FnMut(&mut Xhci) -> Option<T>) -> Option<T> {
    let is_over = timer::time_limit(most_ms, timer::cycles_per_ms());
    loop {
        let is_late = is_over();
        let has_interrupts = {
            let mut place = HOST.lock();
            let host = place.as_mut()?;
            host.take_events();
            let found = look(host);
            if found.is_some() || is_late || host.has_failed() {
                host.waiting.leave();
                return found;
            }
            host.waiting.join();
            host.has_interrupts
        };
        if has_interrupts {
            task::sleep_until_woken(LOOK_AGAIN_MS);
        } else {
            task::give_way();
        }
    }
}

impl Commands {
    fn run(&self, kind: Kind, value: u64, control: u32) -> Option<Event> {
        with(|host| {
            host.waited_command = host.commands.put(kind, value, 0, control);
            host.command_result = None;
            host.ring_doorbell(0, 0);
        })?;
        wait_for(MOST_MS, |host| host.command_result.take()).filter(Event::is_success)
    }
}
