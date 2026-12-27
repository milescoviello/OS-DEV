use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::lock::Lock;
use crate::net;

const MOST: usize = 256;

struct Queue(Lock<VecDeque<Vec<u8>>>);

impl Queue {
    const fn new() -> Self {
        Self(Lock::new(VecDeque::new()))
    }

    fn put(&self, packet: Vec<u8>) -> Option<()> {
        let mut packets = self.0.lock();
        if packets.len() >= MOST || packets.try_reserve(1).is_err() {
            return None;
        }
        packets.push_back(packet);
        Some(())
    }

    fn take(&self) -> Option<Vec<u8>> {
        self.0.lock().pop_front()
    }
}

static TO_SEND: Queue = Queue::new();
static RECEIVED: Queue = Queue::new();

pub fn send(packet: &[u8]) -> Option<()> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(packet.len()).ok()?;
    copy.extend_from_slice(packet);
    TO_SEND.put(copy)?;
    super::wake();
    Some(())
}

pub fn next_to_send() -> Option<Vec<u8>> {
    TO_SEND.take()
}

/// When nobody takes them, new packets are lost, as on any full network.
pub fn hand_over(packet: Vec<u8>) {
    _ = RECEIVED.put(packet);
    net::wake_waiting();
}

pub fn receive(out: &mut [u8]) -> Option<usize> {
    let packet = RECEIVED.take()?;
    let len = packet.len().min(out.len());
    out[..len].copy_from_slice(&packet[..len]);
    Some(len)
}

pub fn forget() {
    while TO_SEND.take().is_some() || RECEIVED.take().is_some() {}
}
