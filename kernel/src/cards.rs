mod intel;
mod realtek;

use core::ffi::{CStr, c_char, c_int};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use capi::export;
use net::filter::Direction;

use crate::lock::{Lock, TaskLock};
use crate::log;
use crate::net::filter::allows;
use crate::once::Once;
use crate::virtio::network as virtio;

pub type Address = [u8; 6];

pub trait Send: core::marker::Send {
    fn send(&mut self, frame: &[u8]) -> Option<()>;
}

pub trait Receive: core::marker::Send {
    fn receive(&mut self, out: &mut [u8]) -> Option<usize>;
}

/// The two halves have a lock each, because waiting for a frame to leave must not keep the ones that arrive waiting.
pub struct Card {
    pub name: &'static CStr,
    pub address: Address,
    pub sender: Sender,
    pub receiver: Receiver,
}

pub enum Sender {
    Intel(intel::Sender),
    Realtek(realtek::Sender),
    Virtio(virtio::Sender),
}

pub enum Receiver {
    Intel(intel::Receiver),
    Realtek(realtek::Receiver),
    Virtio(virtio::Receiver),
}

struct Known {
    name: &'static CStr,
    address: Address,
}

static KNOWN: Once<Option<Known>> = Once::new();
static SENDER: TaskLock<Option<Sender>> = TaskLock::new(None);
static RECEIVER: Lock<Option<Receiver>> = Lock::new(None);
static RECEIVED: AtomicU64 = AtomicU64::new(0);

fn start() -> Option<Known> {
    let Card { name, address, sender, receiver } = intel::start().or_else(realtek::start).or_else(virtio::start)?;
    *SENDER.lock() = Some(sender);
    *RECEIVER.lock() = Some(receiver);
    Some(Known { name, address })
}

fn known() -> Option<&'static Known> {
    KNOWN.done()?.as_ref()
}

pub fn is_there() -> bool {
    KNOWN.get(start).is_some()
}

pub fn name() -> &'static str {
    known().map_or(c"none", |card| card.name).to_str().unwrap_or_default()
}

pub fn address() -> Address {
    known().map_or([0; 6], |card| card.address)
}

pub fn poll_ms() -> u64 {
    if intel::has_interrupts() { 20 } else { 2 }
}

/// What the packet filter refuses counts as sent: the program that sent it must not find out.
pub fn send(frame: &[u8]) -> Option<()> {
    if !allows(Direction::Out, frame) {
        return Some(());
    }
    match SENDER.lock().as_mut()? {
        Sender::Intel(card) => card.send(frame),
        Sender::Realtek(card) => card.send(frame),
        Sender::Virtio(card) => card.send(frame),
    }
}

pub fn receive(out: &mut [u8]) -> Option<usize> {
    loop {
        let len = match RECEIVER.lock().as_mut()? {
            Receiver::Intel(card) => card.receive(out),
            Receiver::Realtek(card) => card.receive(out),
            Receiver::Virtio(card) => card.receive(out),
        }?;
        RECEIVED.fetch_add(1, Relaxed);
        if allows(Direction::In, &out[..len]) {
            return Some(len);
        }
    }
}

export! {
    fn nic_init() -> c_int { if is_there() { 0 } else { -1 } }
    fn nic_name() -> *const c_char { known().map_or(c"none", |card| card.name).as_ptr() }
    fn e1000_report() {
        if let Some((interrupts, no_descriptor, no_buffer)) = intel::counts() {
            let received = RECEIVED.load(Relaxed);
            log!(
                "[e1000] {interrupts} interrupts, {received} frames received, dropped by the card: {no_descriptor} \
                 without a descriptor, {no_buffer} without a buffer"
            );
        }
    }
}
