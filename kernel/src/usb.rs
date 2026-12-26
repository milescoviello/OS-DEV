pub mod ehci;
mod firmware;
pub mod keyboard;
pub mod tablet;
pub mod uhci;
pub mod xhci;

use usb::Data;
use usb::descriptor::{Configuration, DISK, Endpoint, Interface, Transfer};
use usb::mass_storage::{Pipe, Storage};
use usb::request::{self, Setup};

use crate::lock::TaskLock;
use crate::log;
use crate::storage::check;
use crate::task::{give_way, sleep_ms};
use crate::timer::poll;

const DEVICE_DESCRIPTOR: usize = 18;
const SMALLEST_PACKET: u16 = 8;
const MOST_PORTS: usize = 64;

pub static UHCI: Bus<uhci::Uhci> = Bus::new("usb-storage", "UHCI");
pub static EHCI: Bus<ehci::Ehci> = Bus::new("ehci", "EHCI");
pub static XHCI: Bus<xhci::Xhci> = Bus::new("xhci", "xHCI");

#[derive(Clone, Copy)]
pub struct Target {
    address: u8,
    max_packet: u16,
}

pub trait Host {
    const MOST_DATA: usize;

    fn control(&mut self, target: Target, setup: &Setup, data: Data) -> Option<()>;
    fn bulk(&mut self, target: Target, endpoint: &mut Endpoint, data: Data) -> Option<usize>;

    /// The device answers at address 0 until it has its own, and only its first 8 bytes say how long a packet can be.
    fn attach(&mut self, address: u8) -> Option<Target> {
        let mut target = Target { address: 0, max_packet: SMALLEST_PACKET };
        let mut start = [0; 8];
        self.control(target, &request::get_descriptor(request::DEVICE, 8), Data::FromDevice(&mut start))?;
        target.max_packet = u16::from(start[7]).max(SMALLEST_PACKET);
        self.control(target, &request::set_address(address), Data::None)?;
        sleep_ms(10);
        target.address = address;
        Some(target)
    }

    fn open(&mut self, _: Target, _: &[Endpoint]) -> Option<()> {
        Some(())
    }
}

struct Found {
    target: Target,
    vendor: u16,
    product: u16,
    class: u8,
    configuration: [u8; Configuration::MOST_BYTES],
    len: usize,
}

impl Found {
    fn read(host: &mut impl Host, address: u8) -> Option<Self> {
        let target = host.attach(address)?;
        let mut device = [0; DEVICE_DESCRIPTOR];
        let mut header = [0; 9];
        let mut configuration = [0; Configuration::MOST_BYTES];
        for (kind, out) in [(request::DEVICE, &mut device[..]), (request::CONFIGURATION, &mut header[..])] {
            host.control(target, &request::get_descriptor(kind, out.len() as u8), Data::FromDevice(out))?;
        }
        let len = Configuration::total_len(&header)?;
        let whole = request::get_descriptor(request::CONFIGURATION, len as u8);
        host.control(target, &whole, Data::FromDevice(&mut configuration[..len]))?;
        let word = |at: usize| u16::from_le_bytes([device[at], device[at + 1]]);
        Some(Self { target, vendor: word(8), product: word(10), class: device[4], configuration, len })
    }

    fn interface(&self, is_wanted: impl Fn([u8; 3]) -> bool) -> Option<Interface<'_>> {
        Configuration::new(&self.configuration[..self.len])?.interfaces().find(|interface| is_wanted(interface.class))
    }

    fn configure(&self, host: &mut impl Host) -> Option<()> {
        let value = Configuration::new(&self.configuration[..self.len])?.value();
        host.control(self.target, &request::set_configuration(value), Data::None)
    }
}

impl core::fmt::Display for Found {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        let Self { vendor, product, class, .. } = self;
        write!(out, "idVendor={vendor:04x} idProduct={product:04x} bDeviceClass={class:02x}")
    }
}

pub struct Wire<H: 'static> {
    host: &'static TaskLock<Option<H>>,
    target: Target,
    interface: u8,
    input: Endpoint,
    output: Endpoint,
}

impl<H: Host> Pipe for Wire<H> {
    const MOST_DATA: usize = H::MOST_DATA;

    fn send(&mut self, data: &[u8]) -> Option<usize> {
        self.host.lock().as_mut()?.bulk(self.target, &mut self.output, Data::ToDevice(data))
    }

    fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        self.host.lock().as_mut()?.bulk(self.target, &mut self.input, Data::FromDevice(out))
    }

    fn recover(&mut self) {
        sleep_ms(10);
        let mut host = self.host.lock();
        let Some(host) = host.as_mut() else { return };
        let requests = [
            request::reset_mass_storage(self.interface),
            request::clear_halt(self.input.address()),
            request::clear_halt(self.output.address()),
        ];
        requests.iter().for_each(|setup| {
            host.control(self.target, setup, Data::None);
        });
        (self.input.toggle, self.output.toggle) = (false, false);
    }
}

pub struct Bus<H: 'static> {
    host: TaskLock<Option<H>>,
    disk: TaskLock<Option<Storage<Wire<H>>>>,
    name: &'static str,
    controller: &'static str,
}

impl<H: Host> Bus<H> {
    const fn new(name: &'static str, controller: &'static str) -> Self {
        Self { host: TaskLock::new(None), disk: TaskLock::new(None), name, controller }
    }

    fn open_disk(&'static self, found: &Found) -> Option<()> {
        let interface = found.interface(|class| class == DISK)?;
        let input = interface.endpoint(Transfer::Bulk, true)?;
        let output = interface.endpoint(Transfer::Bulk, false)?;
        let mut place = self.host.lock();
        let host = place.as_mut()?;
        found.configure(host)?;
        host.open(found.target, &[input, output])?;
        drop(place);
        let [class, subclass, protocol] = interface.class;
        log!(
            "[{}] enumerated mass-storage: class={class:02x} subclass={subclass:02x} proto={protocol:02x}, \
             device is BOT/SCSI mass-storage: bulk-in=ep{}(maxp={}) bulk-out=ep{}(maxp={})",
            self.name,
            input.number,
            input.max_packet,
            output.number,
            output.max_packet
        );
        let wire = Wire { host: &self.host, target: found.target, interface: interface.number, input, output };
        *self.disk.lock() = Some(Storage::open(wire)?);
        Some(())
    }

    pub fn sectors(&self) -> Option<u64> {
        self.disk.lock().as_ref().map(|disk| disk.blocks)
    }

    pub fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        self.disk.lock().as_mut()?.read(first, out)
    }

    pub fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        self.disk.lock().as_mut()?.write(first, data)
    }

    fn check_disk(&self, can_write: bool) -> Option<()> {
        let (name, controller) = (self.name, self.controller);
        let (maker, blocks, size) = {
            let mut disk = self.disk.lock();
            let disk = disk.as_mut()?;
            (disk.vendor_and_product().unwrap_or([b' '; 24]), disk.blocks, disk.block_size)
        };
        let mib = (blocks * u64::from(size)) >> 20;
        log!(
            "[ ok ] {name} up: READ CAPACITY = {blocks} blocks x {size} bytes ({mib} MiB) via BOT/SCSI over {controller}"
        );
        log!("[{name}] INQUIRY: '{}'", check::Printable(&maker));
        check::show_sectors(name, self);
        if can_write {
            check::check_write(name, self, blocks);
        }
        log!("[ ok ] {name} read self-test complete (bytes above are the real flash-disk content).\n");
        Some(())
    }
}

impl<H: Host> disk::Disk for Bus<H> {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        Bus::read(self, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        Bus::write(self, first, data)
    }
}

/// A stick can be busy for a long time, and other tasks get the CPU meanwhile.
fn wait<T>(most_ms: u64, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    const LOOKS_AT_ONCE: u32 = 64;
    let mut looks = 0u32;
    poll(most_ms, || {
        let found = look();
        looks = looks.wrapping_add(1);
        if found.is_none() && looks.is_multiple_of(LOOKS_AT_ONCE) {
            give_way();
        }
        found
    })
}

/// After a reset of the controller, a device shows up within a tenth of a second, and one with USB 3 can take longer.
fn wait_for_devices(ports: usize, is_connected: impl Fn(usize) -> bool) {
    const STEP_MS: u64 = 20;
    const MOST_STEPS: usize = 50;
    const STEADY_STEPS: usize = 15;
    let mut steady = 0;
    let mut before = [false; MOST_PORTS];
    for _ in 0..MOST_STEPS {
        sleep_ms(STEP_MS);
        let now = core::array::from_fn(|index| index < ports && is_connected(index));
        steady = if now == before { steady + 1 } else { 0 };
        before = now;
        if steady >= STEADY_STEPS && now.contains(&true) {
            return;
        }
    }
}

pub fn poll_input() {
    tablet::poll();
    keyboard::poll(|_, _| {});
}
