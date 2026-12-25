use super::ring::Part;
use super::{Device, Queue, READY};
use crate::cards::{Address, Card, Receive, Send};
use crate::shared::Buffer;

const ID: u16 = 0x1000;
const RECEIVING: u16 = 0;
const SENDING: u16 = 1;
const HAS_ADDRESS: u32 = 1 << 5;
const HAS_CHOSEN_FEATURES: u8 = 0x08;
const MADE_UP_ADDRESS: Address = [0x52, 0x54, 0x00, 0xAB, 0xCD, 0xEF];

const SLOT: usize = 2048;
const HEADER: usize = 10;
const LONGEST: usize = 1514;
const TO_RECEIVE: u16 = 32;
const TO_SEND: u16 = 16;

pub struct Sender {
    queue: Queue,
    frames: Buffer,
    next: u16,
}

pub struct Receiver {
    queue: Queue,
    frames: Buffer,
}

fn start_of(slot: u16) -> usize {
    usize::from(slot) * SLOT
}

impl Receiver {
    fn offer(&mut self, slot: u16) {
        let start = start_of(slot);
        self.queue.offer(slot, &[Part::from_device(&self.frames, start..start + HEADER + LONGEST)]);
    }
}

impl Send for Sender {
    fn send(&mut self, frame: &[u8]) -> Option<()> {
        if frame.is_empty() || frame.len() > LONGEST {
            return None;
        }
        let slot = self.next;
        self.next = (slot + 1) % TO_SEND;
        let start = start_of(slot);
        self.frames.copy_from(start, &[0; HEADER]);
        self.frames.copy_from(start + HEADER, frame);
        let part = Part::to_device(&self.frames, start..start + HEADER + frame.len());
        self.queue.run(slot, &[part]).map(|_| ())
    }
}

impl Receive for Receiver {
    fn receive(&mut self, out: &mut [u8]) -> Option<usize> {
        let finished = self.queue.finished()?;
        let slot = u16::try_from(finished.first).ok().filter(|&slot| slot < TO_RECEIVE)?;
        let len = (finished.len as usize).clamp(HEADER, HEADER + LONGEST) - HEADER;
        let len = len.min(out.len());
        self.frames.copy_to(start_of(slot) + HEADER, &mut out[..len]);
        self.offer(slot);
        self.queue.notify();
        (len != 0).then_some(len)
    }
}

pub fn start() -> Option<Card> {
    let device = Device::find(ID)?;
    let features = device.features() & HAS_ADDRESS;
    device.accept(features);
    device.add_status(HAS_CHOSEN_FEATURES);
    let address =
        if features != 0 { core::array::from_fn(|index| device.setting_u8(index as u16)) } else { MADE_UP_ADDRESS };
    let frames = |count: u16| Buffer::new(usize::from(count) * SLOT);
    let mut receiver = Receiver { queue: device.queue(RECEIVING, TO_RECEIVE)?, frames: frames(TO_RECEIVE)? };
    let sender = Sender { queue: device.queue(SENDING, TO_SEND)?, frames: frames(TO_SEND)?, next: 0 };
    (0..TO_RECEIVE).for_each(|slot| receiver.offer(slot));
    device.add_status(READY);
    receiver.queue.notify();
    let (sender, receiver) = (crate::cards::Sender::Virtio(sender), crate::cards::Receiver::Virtio(receiver));
    Some(Card { name: c"virtio-net", address, sender, receiver })
}
