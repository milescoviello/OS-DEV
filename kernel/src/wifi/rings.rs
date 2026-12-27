use alloc::vec::Vec;

use wifi::messages::{Message, messages};

use super::copying::*;
use super::registers::{NEXT_TO_SEND, Registers};
use crate::shared::Buffer;

const ENTRIES: usize = 256;
const RECEIVE_BUFFER: usize = 4096;

pub struct ReceiveRing {
    addresses: Buffer,
    buffers: Buffer,
    state: Buffer,
    copy: Vec<u8>,
    next: usize,
}

impl ReceiveRing {
    pub fn new() -> Option<Self> {
        let (addresses, buffers) = (Buffer::new(ENTRIES * 4)?, Buffer::new(ENTRIES * RECEIVE_BUFFER)?);
        for index in 0..ENTRIES {
            let address = buffers.address() + (index * RECEIVE_BUFFER) as u64;
            addresses.write(index * 4, (address >> 8) as u32);
        }
        let mut copy = Vec::new();
        copy.try_reserve_exact(RECEIVE_BUFFER).ok()?;
        copy.resize(RECEIVE_BUFFER, 0);
        Some(Self { addresses, buffers, state: Buffer::new(16)?, copy, next: 0 })
    }

    pub fn stop(registers: &Registers) -> Option<()> {
        registers.write(RECEIVE_CONFIG, 0);
        registers.wait_for(RECEIVE_STATE, RECEIVER_IS_IDLE, RECEIVER_IS_IDLE, 10)
    }

    pub fn start(&mut self, registers: &Registers) {
        const FIRST_FREE: u32 = 8;
        self.next = 0;
        self.state.write(0, 0u64);
        for register in [RECEIVE_WRITTEN, RECEIVE_FLUSH, RECEIVE_READ, RECEIVE_FREE] {
            registers.write(register, 0);
        }
        registers.write(RECEIVE_RING_ADDRESS, (self.addresses.address() >> 8) as u32);
        registers.write(RECEIVE_STATUS_ADDRESS, (self.state.address() >> 4) as u32);
        let config = RECEIVES | IGNORES_EMPTY | TELLS_MACHINE | WAITS_FOR_MORE | RING_OF_256;
        registers.write(RECEIVE_CONFIG, config);
        registers.write(RECEIVE_FREE, FIRST_FREE);
    }

    pub fn take(&mut self, registers: &Registers, mut handle: impl FnMut(Message)) {
        const FILLED: u16 = 0xFFF;
        let filled = usize::from(self.state.read::<u16>(0) & FILLED) % ENTRIES;
        if self.next == filled {
            return;
        }
        while self.next != filled {
            self.buffers.copy_to(self.next * RECEIVE_BUFFER, &mut self.copy);
            messages(&self.copy).for_each(&mut handle);
            self.next = (self.next + 1) % ENTRIES;
        }
        // The card stops when the number of free buffers is not a multiple of eight.
        let last = (filled + ENTRIES - 1) % ENTRIES;
        registers.write(RECEIVE_FREE, last as u32 & !7);
    }
}

pub struct SendRing {
    queue: usize,
    count: usize,
    size: usize,
    descriptors: Buffer,
    buffers: Buffer,
    next: usize,
    done: usize,
}

impl SendRing {
    const DESCRIPTOR: usize = 128;

    pub fn new(queue: usize, count: usize, size: usize) -> Option<Self> {
        let (descriptors, buffers) = (Buffer::new(ENTRIES * Self::DESCRIPTOR)?, Buffer::new(count * size)?);
        Some(Self { queue, count, size, descriptors, buffers, next: 0, done: 0 })
    }

    pub fn start(&mut self, registers: &Registers) {
        (self.next, self.done) = (0, 0);
        registers.write(ring_address(self.queue), (self.descriptors.address() >> 8) as u32);
    }

    pub fn next(&self) -> u8 {
        self.next as u8
    }

    fn place(&self) -> usize {
        self.next % self.count * self.size
    }

    pub fn address_of_next(&self) -> u64 {
        self.buffers.address() + self.place() as u64
    }

    fn on_the_way(&self) -> usize {
        (self.next + ENTRIES - self.done) % ENTRIES
    }

    pub fn is_empty(&self) -> bool {
        self.next == self.done
    }

    pub fn has_room(&self) -> bool {
        self.on_the_way() < self.count - 1
    }

    pub fn start_at(&mut self, number: u16, registers: &Registers) {
        (self.next, self.done) = (usize::from(number) % ENTRIES, usize::from(number) % ENTRIES);
        registers.write(NEXT_TO_SEND, (self.queue << 8 | self.next) as u32);
    }

    /// An answer that comes late names a place that the ring has left already.
    pub fn note_done_before(&mut self, number: u16) {
        let place = usize::from(number) % ENTRIES;
        if (place + ENTRIES - self.done) % ENTRIES <= self.on_the_way() {
            self.done = place;
        }
    }

    /// The length of a piece has only 12 bits.
    pub fn put(&mut self, parts: &[&[u8]], first: usize) -> Option<()> {
        const PIECE: usize = 2048;
        const COUNT: usize = 3;
        const MOST: usize = 20;
        let len: usize = parts.iter().map(|part| part.len()).sum();
        if len <= first || len > self.size {
            return None;
        }
        let mut at = self.place();
        for part in parts {
            self.buffers.copy_from(at, part);
            at += part.len();
        }
        let descriptor = self.next * Self::DESCRIPTOR;
        let rest = (first..len).step_by(PIECE).map(|offset| (offset, PIECE.min(len - offset)));
        let pieces = (first > 0).then_some((0, first)).into_iter().chain(rest).take(MOST);
        let mut count = 0;
        for (offset, len) in pieces {
            let address = self.address_of_next() + offset as u64;
            let place = descriptor + COUNT + 1 + count * 6;
            self.descriptors.write(place, address as u16);
            self.descriptors.write(place + 2, (address >> 16) as u16);
            self.descriptors.write(place + 4, (address >> 32) as u16 | (len as u16) << 4);
            count += 1;
        }
        self.descriptors.write(descriptor + COUNT, count as u8);
        Some(())
    }

    pub fn send(&mut self, registers: &Registers) {
        self.next = (self.next + 1) % ENTRIES;
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        registers.write(NEXT_TO_SEND, (self.queue << 8 | self.next) as u32);
    }
}

pub struct Lengths(Buffer);

impl Lengths {
    const QUEUES: usize = 32;
    const REPEATED: usize = 64;
    const QUEUE: usize = (ENTRIES + Self::REPEATED) * 2;

    pub fn new() -> Option<Self> {
        Buffer::new(Self::QUEUES * Self::QUEUE).map(Self)
    }

    pub fn address(&self) -> u64 {
        self.0.address()
    }

    pub fn set(&self, ring: &SendRing, station: u8, len: usize) {
        const CHECKSUM_AND_DELIMITER: usize = 8;
        let words = (len + CHECKSUM_AND_DELIMITER).div_ceil(4) as u16;
        let value = u16::from(station) << 12 | words;
        let start = ring.queue * Self::QUEUE;
        self.0.write(start + ring.next * 2, value);
        if ring.next < Self::REPEATED {
            self.0.write(start + (ENTRIES + ring.next) * 2, value);
        }
    }
}
