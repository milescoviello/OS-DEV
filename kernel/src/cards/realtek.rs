use super::Card;
use crate::memory::PAGE;
use crate::pci;
use crate::port::Port;
use crate::shared::Buffer;
use crate::timer::poll;

const REALTEK: u16 = 0x10EC;
const RTL8139: u16 = 0x8139;

const ADDRESS: u16 = 0x00;
const SEND_STATUS: u16 = 0x10;
const SEND_ADDRESS: u16 = 0x20;
const RECEIVE_ADDRESS: u16 = 0x30;
const COMMAND: u16 = 0x37;
const READ_UP_TO: u16 = 0x38;
const INTERRUPT_STATUS: u16 = 0x3E;
const RECEIVE_CONTROL: u16 = 0x44;
const POWER: u16 = 0x52;

const HAS_NOTHING: u8 = 1 << 0;
const SENDS: u8 = 1 << 2;
const RECEIVES: u8 = 1 << 3;
const RESETS: u8 = 1 << 4;
const RECEIVE_EVENTS: u16 = 1 << 0 | 1 << 1;
const OWN_AND_BROADCASTS: u32 = 1 << 1 | 1 << 3;
/// The last frame goes on after the end of the ring instead of starting again at its front.
const LAST_FRAME_RUNS_OVER: u32 = 1 << 7;
const WAS_SENT: u32 = 1 << 15;

const RING: usize = 8192;
const ROOM_AFTER_RING: usize = 16 + 1520;
const HEADER: usize = 4;
const CHECKSUM: usize = 4;
const IS_GOOD: u16 = 1 << 0;
const NOT_FINISHED: usize = 0xFFF0;
const READ_BEFORE: u16 = 0x10;

const SLOTS: usize = 4;
const SLOT: usize = 2048;
const SHORTEST: usize = 60;
const LONGEST: usize = 1514;
const MOST_MS: u64 = 1000;

#[derive(Clone, Copy)]
struct Ports(u16);

impl Ports {
    fn at<T>(self, register: u16) -> Port<T> {
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        unsafe { Port::new(self.0 + register) }
    }

    fn start_receiving(self, ring: &Buffer) -> Option<()> {
        self.at::<u8>(COMMAND).write(RESETS);
        poll(MOST_MS, || (self.at::<u8>(COMMAND).read() & RESETS == 0).then_some(()))?;
        self.at::<u32>(RECEIVE_ADDRESS).write(ring.address() as u32);
        self.at::<u16>(INTERRUPT_STATUS).write(u16::MAX);
        self.at::<u32>(RECEIVE_CONTROL).write(OWN_AND_BROADCASTS | LAST_FRAME_RUNS_OVER);
        self.at::<u8>(COMMAND).write(SENDS | RECEIVES);
        Some(())
    }
}

pub struct Sender {
    ports: Ports,
    frames: Buffer,
    next: usize,
}

pub struct Receiver {
    ports: Ports,
    ring: Buffer,
    at: usize,
}

impl super::Send for Sender {
    fn send(&mut self, frame: &[u8]) -> Option<()> {
        if frame.len() > SLOT {
            return None;
        }
        let slot = self.next;
        self.next = (slot + 1) % SLOTS;
        let (start, register) = (slot * SLOT, slot as u16 * 4);
        let len = frame.len().max(SHORTEST);
        self.frames.copy_from(start, &[0; SHORTEST]);
        self.frames.copy_from(start, frame);
        self.ports.at::<u32>(SEND_ADDRESS + register).write(self.frames.address() as u32 + start as u32);
        let status = self.ports.at::<u32>(SEND_STATUS + register);
        status.write(len as u32);
        poll(MOST_MS, || (status.read() & WAS_SENT != 0).then_some(()))
    }
}

impl super::Receive for Receiver {
    fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        if self.ports.at::<u8>(COMMAND).read() & HAS_NOTHING != 0 {
            return None;
        }
        self.ports.at::<u16>(INTERRUPT_STATUS).write(RECEIVE_EVENTS);
        let status: u16 = self.ring.read(self.at);
        let len = usize::from(self.ring.read::<u16>(self.at + 2));
        if len == NOT_FINISHED {
            return None;
        }
        if status & IS_GOOD == 0 || !(CHECKSUM..=LONGEST + CHECKSUM).contains(&len) {
            // The place of the next frame follows from this length, so after a wrong one only a new start helps.
            self.ports.start_receiving(&self.ring);
            self.at = 0;
            return None;
        }
        let frame = (len - CHECKSUM).min(out.len());
        self.ring.copy_to(self.at + HEADER, &mut out[..frame]);
        self.at = (self.at + HEADER + len).next_multiple_of(4) % RING;
        self.ports.at::<u16>(READ_UP_TO).write((self.at as u16).wrapping_sub(READ_BEFORE));
        Some(frame)
    }
}

pub fn start() -> Option<Card> {
    let device = pci::find(REALTEK, RTL8139)?;
    device.enable_ports_and_registers();
    let ports = Ports(device.ports(0));
    ports.at::<u8>(POWER).write(0);
    ports.at::<u8>(COMMAND).write(0);
    let (ring, frames) = (Buffer::new(RING + ROOM_AFTER_RING)?, Buffer::new((SLOTS * SLOT).max(PAGE as usize))?);
    if !ring.is_below_4_gib() || !frames.is_below_4_gib() {
        return None;
    }
    device.let_it_use_memory();
    ports.start_receiving(&ring)?;
    let address = core::array::from_fn(|index| ports.at::<u8>(ADDRESS + index as u16).read());
    let sender = super::Sender::Realtek(Sender { ports, frames, next: 0 });
    let receiver = super::Receiver::Realtek(Receiver { ports, ring, at: 0 });
    Some(Card { name: c"rtl8139", address, sender, receiver })
}
