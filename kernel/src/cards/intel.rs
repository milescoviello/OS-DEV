use core::sync::atomic::{AtomicU64, Ordering::*, fence};

use super::{Address, Card};
use crate::cpu;
use crate::cpu::{Registers, msi};
use crate::log;
use crate::net;
use crate::once::Once;
use crate::pci::{self, Device};
use crate::shared::{Buffer, Shared};
use crate::task::sleep_ms;
use crate::timer::poll;

const INTEL: u16 = 0x8086;
/// The first is QEMU's, the second its PCI Express one, and the rest are in desktops and laptops from 2013 to 2018.
const CARDS: [u16; 11] = [0x100E, 0x10D3, 0x153A, 0x153B, 0x1559, 0x155A, 0x15B7, 0x15B8, 0x15D7, 0x15D8, 0x15E3];
const REGISTERS: u64 = 0x20000;
const FRAME_ENDS_MS: u64 = 10;

const CONTROL: usize = 0x0000;
const FINDS_SPEED: u32 = 1 << 5;
const LINK_UP: u32 = 1 << 6;
const LINK_RESET: u32 = 1 << 3;
const FIXED_SPEED_AND_DUPLEX: u32 = 1 << 11 | 1 << 12;
const RESET: u32 = 1 << 26;
const RESET_ENDS_MS: u64 = 20;
const STATE: usize = 0x0008;
const HAS_LINK: u32 = 1 << 1;
const EEPROM: usize = 0x0014;
const EEPROM_START: u32 = 1 << 0;
const EEPROM_DONE: u32 = 1 << 4;
const INTERRUPT_CAUSE: usize = 0x00C0;
const INTERRUPT_GAP: usize = 0x00C4;
const GAP_UNITS_PER_US: u32 = 4;
const GAP_US: u32 = 50;
const INTERRUPTS_ON: usize = 0x00D0;
const INTERRUPTS_OFF: usize = 0x00D8;
const HAS_RECEIVED: u32 = 1 << 7;
const FEW_LEFT: u32 = 1 << 4;
const DROPPED_NO_DESCRIPTOR: usize = 0x4010;
const DROPPED_NO_BUFFER: usize = 0x40A0;
const MULTICAST: usize = 0x5200;
const MULTICAST_WORDS: usize = 128;
const ADDRESS_LOW: usize = 0x5400;
const ADDRESS_HIGH: usize = 0x5404;
const ADDRESS_IS_VALID: u32 = 1 << 31;

const RECEIVE_CONTROL: usize = 0x0100;
const RECEIVES: u32 = 1 << 1;
const TAKES_BROADCASTS: u32 = 1 << 15;
const REMOVES_CHECKSUM: u32 = 1 << 26;
const SEND_CONTROL: usize = 0x0400;
const SENDS: u32 = 1 << 1;
const PADS_SHORT: u32 = 1 << 3;
const USUAL_COLLISIONS: u32 = 0x0F << 4 | 0x40 << 12;
const SEND_GAP: usize = 0x0410;
const USUAL_GAP: u32 = 0x0060_200A;

const RECEIVE_RING: usize = 0x2800;
const SEND_RING: usize = 0x3800;
const RING_HIGH: usize = 0x04;
const RING_BYTES: usize = 0x08;
const RING_HEAD: usize = 0x10;
const RING_TAIL: usize = 0x18;

const DESCRIPTOR: usize = 16;
const LENGTH: usize = 8;
const SEND_COMMAND: usize = 11;
const STATUS: usize = 12;
const IS_DONE: u8 = 1 << 0;
const WHOLE_FRAME_WITH_CHECKSUM_AND_REPORT: u8 = 1 << 0 | 1 << 1 | 1 << 3;

const FRAME: usize = 2048;
const TO_RECEIVE: usize = 512;
const TO_SEND: usize = 16;
const MOST_MS: u64 = 1000;

static CARD: Once<Shared> = Once::new();
static INTERRUPTS: AtomicU64 = AtomicU64::new(0);
static NO_DESCRIPTOR: AtomicU64 = AtomicU64::new(0);
static NO_BUFFER: AtomicU64 = AtomicU64::new(0);

struct Ring {
    card: &'static Shared,
    descriptors: Buffer,
    frames: Buffer,
    register: usize,
    count: usize,
    next: usize,
}

pub struct Sender(Ring);
pub struct Receiver(Ring);

impl Ring {
    fn new(card: &'static Shared, register: usize, count: usize) -> Option<Self> {
        let (descriptors, frames) = (Buffer::new(count * DESCRIPTOR)?, Buffer::new(count * FRAME)?);
        for index in 0..count {
            descriptors.write(index * DESCRIPTOR, frames.address() + (index * FRAME) as u64);
        }
        card.write(register, descriptors.address() as u32);
        card.write(register + RING_HIGH, (descriptors.address() >> 32) as u32);
        card.write(register + RING_BYTES, (count * DESCRIPTOR) as u32);
        card.write(register + RING_HEAD, 0u32);
        Some(Self { card, descriptors, frames, register, count, next: 0 })
    }

    fn set_tail(&self, index: usize) {
        fence(Release);
        self.card.write(self.register + RING_TAIL, index as u32);
    }

    fn is_done(&self, index: usize) -> bool {
        let is_done = self.descriptors.read::<u8>(index * DESCRIPTOR + STATUS) & IS_DONE != 0;
        fence(Acquire);
        is_done
    }

    fn advance(&mut self) -> usize {
        let index = self.next;
        self.next = (index + 1) % self.count;
        index
    }
}

impl super::Send for Sender {
    fn send(&mut self, frame: &[u8]) -> Option<()> {
        let Self(ring) = self;
        if frame.is_empty() || frame.len() > FRAME {
            return None;
        }
        poll(MOST_MS, || ring.is_done(ring.next).then_some(()))?;
        let index = ring.advance();
        let at = index * DESCRIPTOR;
        ring.frames.copy_from(index * FRAME, frame);
        ring.descriptors.write(at + LENGTH, frame.len() as u16);
        ring.descriptors.write(at + SEND_COMMAND, WHOLE_FRAME_WITH_CHECKSUM_AND_REPORT);
        ring.descriptors.write(at + STATUS, 0u8);
        ring.set_tail(ring.next);
        Some(())
    }
}

impl super::Receive for Receiver {
    fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        let Self(ring) = self;
        if !ring.is_done(ring.next) {
            return None;
        }
        let index = ring.advance();
        let at = index * DESCRIPTOR;
        let len = usize::from(ring.descriptors.read::<u16>(at + LENGTH)).min(FRAME).min(out.len());
        ring.frames.copy_to(index * FRAME, &mut out[..len]);
        ring.descriptors.write(at + STATUS, 0u8);
        ring.set_tail(index);
        count_dropped(ring.card);
        Some(len)
    }
}

/// Reading these registers clears them.
fn count_dropped(card: &Shared) {
    NO_DESCRIPTOR.fetch_add(card.read::<u32>(DROPPED_NO_DESCRIPTOR).into(), Relaxed);
    NO_BUFFER.fetch_add(card.read::<u32>(DROPPED_NO_BUFFER).into(), Relaxed);
}

pub fn has_link() -> Option<bool> {
    CARD.done().map(|card| card.read::<u32>(STATE) & HAS_LINK != 0)
}

pub fn has_interrupts() -> bool {
    INTERRUPTS.load(Relaxed) != 0
}

pub fn counts() -> Option<(u64, u64, u64)> {
    count_dropped(CARD.done()?);
    Some((INTERRUPTS.load(Relaxed), NO_DESCRIPTOR.load(Relaxed), NO_BUFFER.load(Relaxed)))
}

/// Reading the cause also ends the interrupt.
unsafe extern "C" fn has_received(_: *mut Registers) {
    if CARD.done().is_some_and(|card| card.read::<u32>(INTERRUPT_CAUSE) != 0) {
        INTERRUPTS.fetch_add(1, Relaxed);
        net::wake_waiting();
    }
}

fn read_eeprom(card: &Shared, word: u8) -> [u8; 2] {
    card.write(EEPROM, u32::from(word) << 8 | EEPROM_START);
    let done = poll(100, || Some(card.read::<u32>(EEPROM)).filter(|value| value & EEPROM_DONE != 0));
    ((done.unwrap_or(0) >> 16) as u16).to_le_bytes()
}

fn own_address(card: &Shared) -> Address {
    let (low, high): (u32, u32) = (card.read(ADDRESS_LOW), card.read(ADDRESS_HIGH));
    let ([a, b, c, d], [e, f, ..]) = (low.to_le_bytes(), high.to_le_bytes());
    if high & ADDRESS_IS_VALID != 0 && [a, b, c, d, e, f] != [0; 6] {
        return [a, b, c, d, e, f];
    }
    let [[a, b], [c, d], [e, f]] = [0, 1, 2].map(|word| read_eeprom(card, word));
    [a, b, c, d, e, f]
}

fn connect_line(line: u8) -> Option<&'static str> {
    if line >= 16 {
        return None;
    }
    cpu::install_line(line, Some(has_received));
    cpu::move_pci_line_to_io_apic(line);
    Some(if cpu::is_line_on_io_apic(line) { "I/O APIC, level/active-low" } else { "8259 PIC" })
}

/// The line that the firmware names never fires on a Latitude 3340.
fn turn_on_interrupts(card: &Shared, device: Device) {
    card.read::<u32>(INTERRUPT_CAUSE);
    let line = device.interrupt_line();
    match msi::connect_only(device, Some(has_received)) {
        Some(vector) => log!("[ ok ] e1000: interrupt-driven RX enabled (message to vector {vector})"),
        None => match connect_line(line) {
            Some(controller) => log!("[ ok ] e1000: interrupt-driven RX enabled (IRQ {line}, {controller})"),
            None => return log!("[e1000] no interrupt, so it is asked for frames"),
        },
    }
    card.write(INTERRUPT_GAP, GAP_US * GAP_UNITS_PER_US);
    card.write(INTERRUPTS_ON, HAS_RECEIVED | FEW_LEFT);
}

/// A card that a kernel used before this one still has some of its descriptors, and its rings can only be set after a
/// reset. Right after that, reading a register can hang the machine.
fn reset(card: &Shared) {
    let control: u32 = card.read(CONTROL);
    card.write(CONTROL, control | RESET);
    sleep_ms(RESET_ENDS_MS);
    card.write(INTERRUPTS_OFF, u32::MAX);
    card.write(CONTROL, (control | FINDS_SPEED | LINK_UP) & !(LINK_RESET | FIXED_SPEED_AND_DUPLEX));
    sleep_ms(RESET_ENDS_MS);
}

pub fn start() -> Option<Card> {
    let device = CARDS.into_iter().find_map(|id| pci::find(INTEL, id))?;
    device.enable_registers();
    let start = device.memory(0)?;
    // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
    let card = CARD.get(|| unsafe { Shared::registers(start..start + REGISTERS) });
    card.write(INTERRUPTS_OFF, u32::MAX);
    [RECEIVE_CONTROL, SEND_CONTROL].into_iter().for_each(|control| card.write(control, 0u32));
    sleep_ms(FRAME_ENDS_MS);
    let address = own_address(card);
    reset(card);
    let [a, b, c, d, e, f] = address;
    card.write(ADDRESS_LOW, u32::from_le_bytes([a, b, c, d]));
    card.write(ADDRESS_HIGH, u32::from_le_bytes([e, f, 0, 0]) | ADDRESS_IS_VALID);
    (0..MULTICAST_WORDS).for_each(|word| card.write(MULTICAST + word * 4, 0u32));

    let receiving = [TO_RECEIVE, TO_RECEIVE / 4].into_iter().find_map(|count| Ring::new(card, RECEIVE_RING, count))?;
    device.let_it_use_memory();
    receiving.set_tail(receiving.count - 1);
    card.write(RECEIVE_CONTROL, RECEIVES | TAKES_BROADCASTS | REMOVES_CHECKSUM);
    let sending = Ring::new(card, SEND_RING, TO_SEND)?;
    (0..TO_SEND).for_each(|index| sending.descriptors.write(index * DESCRIPTOR + STATUS, IS_DONE));
    sending.set_tail(0);
    card.write(SEND_GAP, USUAL_GAP);
    card.write(SEND_CONTROL, SENDS | PADS_SHORT | USUAL_COLLISIONS);
    turn_on_interrupts(card, device);
    let (sender, receiver) = (super::Sender::Intel(Sender(sending)), super::Receiver::Intel(Receiver(receiving)));
    Some(Card { name: c"e1000", address, sender, receiver })
}
