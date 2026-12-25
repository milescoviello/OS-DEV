mod intel;
mod realtek;

use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use capi::export;

use crate::bindings::{FW_IN, FW_OUT, fw_check};
use crate::lock::{Lock, TaskLock};
use crate::log;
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

fn is_allowed(direction: u32, frame: &[u8]) -> bool {
    // SAFETY: the filter only reads the frame.
    unsafe { fw_check(direction as c_int, frame.as_ptr().cast(), frame.len() as c_int) != 0 }
}

/// What the packet filter refuses counts as sent: the program that sent it must not find out.
fn send(frame: &[u8]) -> Option<()> {
    if !is_allowed(FW_OUT, frame) {
        return Some(());
    }
    match SENDER.lock().as_mut()? {
        Sender::Intel(card) => card.send(frame),
        Sender::Realtek(card) => card.send(frame),
        Sender::Virtio(card) => card.send(frame),
    }
}

fn receive(out: &mut [u8]) -> Option<usize> {
    let len = match RECEIVER.lock().as_mut()? {
        Receiver::Intel(card) => card.receive(out),
        Receiver::Realtek(card) => card.receive(out),
        Receiver::Virtio(card) => card.receive(out),
    }?;
    RECEIVED.fetch_add(1, Relaxed);
    is_allowed(FW_IN, &out[..len]).then_some(len)
}

export! {
    fn nic_init() -> c_int { if KNOWN.get(start).is_some() { 0 } else { -1 } }
    fn nic_name() -> *const c_char { known().map_or(c"none", |card| card.name).as_ptr() }
    fn nic_mac() -> *const u8 {
        static NONE: Address = [0; 6];
        known().map_or(&NONE, |card| &card.address).as_ptr()
    }
    fn nic_rx_total() -> u64 { RECEIVED.load(Relaxed) }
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

export! {
    unsafe fn nic_send(frame: *const c_void, len: u16) -> c_int {
        let frame = core::slice::from_raw_parts(frame.cast(), len.into());
        if send(frame).is_some() { 0 } else { -1 }
    }
    unsafe fn nic_receive(out: *mut c_void, room: u16) -> c_int {
        receive(core::slice::from_raw_parts_mut(out.cast(), room.into())).map_or(0, |len| len as c_int)
    }
    unsafe fn e1000_drop_counts(no_descriptor: *mut u64, no_buffer: *mut u64) {
        let counts = intel::counts().unwrap_or_default();
        no_descriptor.write(counts.1);
        no_buffer.write(counts.2);
    }
}
