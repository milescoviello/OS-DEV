mod intel;
mod realtek;

use core::ffi::CStr;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use net::filter::Direction;

use crate::lock::{Lock, TaskLock};
use crate::net::filter::allows;
use crate::once::Once;
use crate::task::sleep_ms;
use crate::timer::Deadline;
use crate::virtio::network as virtio;
use crate::{log, wifi};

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
static USES_WIFI: AtomicBool = AtomicBool::new(false);
static RECEIVED: Traffic = Traffic::new();
static SENT: Traffic = Traffic::new();
static INSIDE: Traffic = Traffic::new();

struct Traffic {
    frames: AtomicU64,
    bytes: AtomicU64,
}

impl Traffic {
    const fn new() -> Self {
        Self { frames: AtomicU64::new(0), bytes: AtomicU64::new(0) }
    }

    fn add(&self, len: usize) {
        self.frames.fetch_add(1, Relaxed);
        self.bytes.fetch_add(len as u64, Relaxed);
    }

    fn counts(&self) -> [u64; 2] {
        [&self.bytes, &self.frames].map(|count| count.load(Relaxed))
    }
}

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
    KNOWN.get(start).is_some() || USES_WIFI.load(Relaxed)
}

pub fn has_cable() -> bool {
    KNOWN.get(start).is_some() && intel::has_link().unwrap_or(true)
}

pub fn is_connected() -> bool {
    USES_WIFI.load(Relaxed) || has_cable()
}

pub fn is_connected_within(most_ms: u64) -> bool {
    const LOOK_AGAIN_MS: u64 = 50;
    let end = Deadline::after_ms(most_ms);
    while !is_connected() && !end.is_over() {
        sleep_ms(LOOK_AGAIN_MS);
    }
    is_connected()
}

pub fn use_wifi(is_used: bool) -> bool {
    USES_WIFI.swap(is_used, Relaxed) != is_used
}

pub fn name() -> &'static str {
    known().map_or(c"none", |card| card.name).to_str().unwrap_or_default()
}

pub fn address() -> Address {
    if USES_WIFI.load(Relaxed) {
        return wifi::address();
    }
    known().map_or([0; 6], |card| card.address)
}

pub fn have_interrupts() -> bool {
    USES_WIFI.load(Relaxed) || intel::has_interrupts()
}

pub fn poll_ms() -> u64 {
    if have_interrupts() { 20 } else { 2 }
}

/// What the packet filter refuses counts as sent: the program that sent it must not find out.
pub fn send(frame: &[u8]) -> Option<()> {
    if !allows(Direction::Out, frame) {
        return Some(());
    }
    SENT.add(frame.len());
    if USES_WIFI.load(Relaxed) {
        return wifi::send(frame);
    }
    match SENDER.lock().as_mut()? {
        Sender::Intel(card) => card.send(frame),
        Sender::Realtek(card) => card.send(frame),
        Sender::Virtio(card) => card.send(frame),
    }
}

pub fn receive(out: &mut [u8]) -> Option<usize> {
    loop {
        let len = if USES_WIFI.load(Relaxed) {
            wifi::receive(out)?
        } else {
            match RECEIVER.lock().as_mut()? {
                Receiver::Intel(card) => card.receive(out),
                Receiver::Realtek(card) => card.receive(out),
                Receiver::Virtio(card) => card.receive(out),
            }?
        };
        RECEIVED.add(len);
        if allows(Direction::In, &out[..len]) {
            return Some(len);
        }
    }
}

pub fn count_inside(len: usize) {
    INSIDE.add(len);
}

pub fn traffic() -> ([u64; 2], [u64; 2]) {
    (RECEIVED.counts(), SENT.counts())
}

pub fn print_traffic(out: &mut impl Write) -> fmt::Result {
    let ([received, frames], [sent, frames_sent]) = traffic();
    writeln!(out, "Inter-|   Receive                                                |  Transmit")?;
    writeln!(
        out,
        " face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed"
    )?;
    let [inside, frames_inside] = INSIDE.counts();
    for (name, received, frames, sent, frames_sent) in
        [("lo", inside, frames_inside, inside, frames_inside), ("eth0", received, frames, sent, frames_sent)]
    {
        write!(out, "{name:>6}: {received:7} {frames:7}    0    0    0     0          0         0 ")?;
        writeln!(out, "{sent:8} {frames_sent:7}    0    0    0     0       0          0")?;
    }
    Ok(())
}

pub fn report() {
    if let Some((interrupts, no_descriptor, no_buffer)) = intel::counts() {
        let [_, received] = RECEIVED.counts();
        log!(
            "[e1000] {interrupts} interrupts, {received} frames received, dropped by the card: {no_descriptor} \
             without a descriptor, {no_buffer} without a buffer"
        );
    }
}
