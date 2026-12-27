use usb::Data;
use usb::descriptor::{Endpoint, Interface, Transfer};
use usb::mass_storage::{Pipe, Storage};
use usb::request;

use super::super::{Facts, Found, check_disk};
use super::slot::{Handle, Place, bulk, control, open, settle};
use crate::log;
use crate::once::Once;
use crate::shared::Buffer;
use crate::storage::removable::{self, Removable};

pub const MOST_DISKS: usize = removable::MOST;
const MOST_DATA: usize = 0x1_0000;
const MOST_SERIAL: usize = 64;
const NAMES: [&str; MOST_DISKS] = ["xhci", "xhci1", "xhci2", "xhci3"];

/// One entry of a ring cannot cross 64 KiB.
struct Memory {
    buffer: Buffer,
    at: usize,
}

struct Pipes {
    handle: Handle,
    interface: u8,
    input: Endpoint,
    output: Endpoint,
    memory: &'static Memory,
}

#[derive(PartialEq, Eq)]
struct Identity {
    vendor: u16,
    product: u16,
    serial: [u8; MOST_SERIAL],
}

static DISKS: Removable<Storage<Pipes>, Identity> = Removable::new();
static MEMORY: [Once<Option<Memory>>; MOST_DISKS] = [const { Once::new() }; MOST_DISKS];

impl Memory {
    fn new() -> Option<Self> {
        let buffer = Buffer::new(2 * MOST_DATA)?;
        let at = (buffer.address().next_multiple_of(MOST_DATA as u64) - buffer.address()) as usize;
        Some(Self { buffer, at })
    }

    fn address(&self) -> u64 {
        self.buffer.address() + self.at as u64
    }
}

impl Pipe for Pipes {
    const MOST_DATA: usize = MOST_DATA;

    fn send(&mut self, data: &[u8]) -> Option<usize> {
        self.memory.buffer.copy_from(self.memory.at, data);
        bulk(self.handle, &self.output, self.memory.address(), data.len())
    }

    fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        let moved = bulk(self.handle, &self.input, self.memory.address(), out.len())?;
        self.memory.buffer.copy_to(self.memory.at, &mut out[..moved]);
        Some(moved)
    }

    fn recover(&mut self) {
        settle();
        for setup in [
            request::reset_mass_storage(self.interface),
            request::clear_halt(self.input.address()),
            request::clear_halt(self.output.address()),
        ] {
            control(self.handle, &setup, Data::None);
        }
    }
}

fn serial_of(found: &Found<Handle>) -> [u8; MOST_SERIAL] {
    let mut serial = [0; MOST_SERIAL];
    if found.serial != 0 {
        let setup = request::get_string(found.serial, MOST_SERIAL as u8);
        control(found.target, &setup, Data::FromDevice(&mut serial));
    }
    serial
}

pub fn add(place: Place, found: &Found<Handle>, interface: &Interface) -> Option<()> {
    let input = interface.endpoint(Transfer::Bulk, true)?;
    let output = interface.endpoint(Transfer::Bulk, false)?;
    let handle = found.target;
    open(handle, &[(input, Transfer::Bulk, None), (output, Transfer::Bulk, None)], None)?;
    let identity = Identity { vendor: found.vendor, product: found.product, serial: serial_of(found) };
    let index = DISKS.add(identity, |index| {
        let memory = MEMORY[index].get(Memory::new).as_ref()?;
        Storage::open(Pipes { handle, interface: interface.number, input, output, memory })
    })?;
    log!(
        "[xhci] port {place}: {found} is the disk {}, bulk-in=ep{}(maxp={}) bulk-out=ep{}(maxp={})",
        NAMES[index],
        input.number,
        input.max_packet,
        output.number,
        output.max_packet
    );
    Some(())
}

pub fn remove(handle: Handle) {
    if let Some(index) = DISKS.remove(|disk| disk.pipe().handle == handle) {
        log!("[xhci] the disk {} is gone", NAMES[index]);
    }
}

pub fn sectors(index: usize) -> Option<u64> {
    DISKS.look(index, |disk| disk.blocks)
}

pub fn read(index: usize, first: u64, out: &mut [u8]) -> Option<()> {
    DISKS.run(index, |disk| disk.read(first, out))
}

pub fn write(index: usize, first: u64, data: &[u8]) -> Option<()> {
    DISKS.run(index, |disk| disk.write(first, data))
}

struct ByIndex(usize);

impl disk::Disk for ByIndex {
    fn read(&self, first: u64, out: &mut [u8]) -> Option<()> {
        read(self.0, first, out)
    }

    fn write(&self, first: u64, data: &[u8]) -> Option<()> {
        write(self.0, first, data)
    }
}

pub fn check(index: usize, can_write: bool) {
    let facts = DISKS.run(index, |disk| {
        Some(Facts {
            maker: disk.vendor_and_product().unwrap_or([b' '; 24]),
            blocks: disk.blocks,
            block_size: disk.block_size,
        })
    });
    if let Some(facts) = facts {
        check_disk((NAMES[index], "xHCI"), &facts, &ByIndex(index), can_write);
    }
}
