pub mod block;
pub mod console;
pub mod entropy;
pub mod network;
pub mod ring;

use crate::pci;
use crate::port::Port;
use crate::timer::poll;
use ring::{Finished, Part, Ring};

const VENDOR: u16 = 0x1AF4;

const OFFERED_FEATURES: u16 = 0x00;
const FEATURES: u16 = 0x04;
const QUEUE_FRAME: u16 = 0x08;
const QUEUE_SIZE: u16 = 0x0C;
const QUEUE: u16 = 0x0E;
const NOTIFY: u16 = 0x10;
const STATUS: u16 = 0x12;
const INTERRUPT: u16 = 0x13;
const CHANGE_MESSAGE: u16 = 0x14;
const QUEUE_MESSAGE: u16 = 0x16;
const SETTINGS: u16 = 0x14;

const NOTICED: u8 = 0x01;
const HAS_DRIVER: u8 = 0x02;
const READY: u8 = 0x04;
const FAILED: u8 = 0x80;

const NO_MESSAGE: u16 = 0xFFFF;
const MOST_MS: u64 = 5000;

#[derive(Clone, Copy)]
struct Device {
    pci: pci::Device,
    ports: u16,
}

impl Device {
    fn find(id: u16) -> Option<Self> {
        let pci = pci::find(VENDOR, id)?;
        pci.enable_ports_and_registers();
        let device = Self { pci, ports: pci.ports(0) };
        device.status().write(0);
        pci.let_it_use_memory();
        device.add_status(NOTICED);
        device.add_status(HAS_DRIVER);
        Some(device)
    }

    fn port<T>(self, offset: u16) -> Port<T> {
        // SAFETY: the device says its registers are here, and it only gets addresses of buffers made for it.
        unsafe { Port::new(self.ports + offset) }
    }

    fn status(self) -> Port<u8> {
        self.port(STATUS)
    }

    fn add_status(self, bits: u8) {
        self.status().write(self.status().read() | bits);
    }

    fn stop(self) {
        self.status().write(0);
    }

    /// The message registers move the settings, so these are for devices that do not use them.
    fn setting_u8(self, offset: u16) -> u8 {
        self.port::<u8>(SETTINGS + offset).read()
    }

    fn setting_u64(self, offset: u16) -> u64 {
        let word = |at| u64::from(self.port::<u32>(SETTINGS + offset + at).read());
        word(0) | word(4) << 32
    }

    fn features(self) -> u32 {
        self.port::<u32>(OFFERED_FEATURES).read()
    }

    fn accept(self, features: u32) {
        self.port::<u32>(FEATURES).write(features);
    }

    fn queue(self, index: u16, least_size: u16) -> Option<Queue> {
        self.port::<u16>(QUEUE).write(index);
        let size = self.port::<u16>(QUEUE_SIZE).read();
        let Some(ring) = Some(size).filter(|&size| size >= least_size).and_then(Ring::new) else {
            self.add_status(FAILED);
            return None;
        };
        self.port::<u32>(QUEUE_FRAME).write((ring.address() / crate::memory::PAGE) as u32);
        Some(Queue { device: self, index, ring })
    }

    fn can_signal(self, queue: &Queue) -> bool {
        self.port::<u16>(CHANGE_MESSAGE).write(NO_MESSAGE);
        self.port::<u16>(QUEUE).write(queue.index);
        self.port::<u16>(QUEUE_MESSAGE).write(0);
        self.port::<u16>(QUEUE_MESSAGE).read() == 0
    }
}

struct Queue {
    device: Device,
    index: u16,
    ring: Ring,
}

impl Queue {
    fn offer(&mut self, first: u16, parts: &[Part]) {
        self.ring.offer(first, parts);
    }

    fn notify(&self) {
        self.device.port::<u16>(NOTIFY).write(self.index);
    }

    fn finished(&mut self) -> Option<Finished> {
        let finished = self.ring.finished()?;
        self.device.port::<u8>(INTERRUPT).read();
        Some(finished)
    }

    /// Without an answer, the device can still write to the parts later.
    fn run(&mut self, first: u16, parts: &[Part]) -> Option<u32> {
        self.offer(first, parts);
        self.notify();
        poll(MOST_MS, || self.finished()).map(|finished| finished.len)
    }
}
