pub mod ehci;
mod firmware;
pub mod inputs;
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
}

struct Found<T = Target> {
    target: T,
    vendor: u16,
    product: u16,
    class: u8,
    serial: u8,
    descriptor: [u8; DEVICE_DESCRIPTOR],
    configuration: [u8; Configuration::MOST_BYTES],
    len: usize,
}

impl<T: Copy> Found<T> {
    fn read_from(target: T, most: usize, mut control: impl FnMut(&Setup, Data) -> Option<()>) -> Option<Self> {
        let mut device = [0; DEVICE_DESCRIPTOR];
        let mut header = [0; 9];
        let mut configuration = [0; Configuration::MOST_BYTES];
        for (kind, out) in [(request::DEVICE, &mut device[..]), (request::CONFIGURATION, &mut header[..])] {
            control(&request::get_descriptor(kind, out.len() as u16), Data::FromDevice(out))?;
        }
        let len = Configuration::total_len(&header)?.min(most);
        let whole = request::get_descriptor(request::CONFIGURATION, len as u16);
        control(&whole, Data::FromDevice(&mut configuration[..len]))?;
        let word = |at: usize| u16::from_le_bytes([device[at], device[at + 1]]);
        let (vendor, product, class, serial) = (word(8), word(10), device[4], device[16]);
        Some(Self { target, vendor, product, class, serial, descriptor: device, configuration, len })
    }

    fn configuration(&self) -> Option<Configuration<'_>> {
        Configuration::new(&self.configuration[..self.len])
    }

    fn interfaces(&self) -> impl Iterator<Item = Interface<'_>> {
        self.configuration().into_iter().flat_map(|configuration| configuration.interfaces())
    }

    fn interface(&self, is_wanted: impl Fn([u8; 3]) -> bool) -> Option<Interface<'_>> {
        self.interfaces().find(|interface| is_wanted(interface.class))
    }
}

impl Found {
    fn read(host: &mut impl Host, address: u8) -> Option<Self> {
        const MOST_BYTES: usize = 255;
        let target = host.attach(address)?;
        Self::read_from(target, MOST_BYTES, |setup, data| host.control(target, setup, data))
    }

    fn configure(&self, host: &mut impl Host) -> Option<()> {
        host.control(self.target, &request::set_configuration(self.configuration()?.value()), Data::None)
    }
}

impl<T> core::fmt::Display for Found<T> {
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
        let facts = {
            let mut disk = self.disk.lock();
            let disk = disk.as_mut()?;
            Facts {
                maker: disk.vendor_and_product().unwrap_or([b' '; 24]),
                blocks: disk.blocks,
                block_size: disk.block_size,
            }
        };
        check_disk((self.name, self.controller), &facts, self, can_write);
        Some(())
    }
}

struct Facts {
    maker: [u8; 24],
    blocks: u64,
    block_size: u32,
}

fn check_disk((name, controller): (&str, &str), facts: &Facts, disk: &impl disk::Disk, can_write: bool) {
    let &Facts { ref maker, blocks, block_size } = facts;
    let mib = (blocks * u64::from(block_size)) >> 20;
    log!(
        "[ ok ] {name} up: READ CAPACITY = {blocks} blocks x {block_size} bytes ({mib} MiB) via BOT/SCSI over {controller}"
    );
    log!("[{name}] INQUIRY: '{}'", check::Printable(maker));
    check::show_sectors(name, disk);
    if can_write {
        check::check_write(name, disk, blocks);
    }
    log!("[ ok ] {name} read self-test complete (bytes above are the real flash-disk content).\n");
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
    xhci::poll_events();
    inputs::repeat();
}
