use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::*};

use crate::cpu::Registers;
use crate::cpu::interrupt::irq_install_handler;
use crate::lock::NoInterrupts;
use crate::memory::flush;
use crate::port::Port;
use crate::{input, timer};

const COM1_IRQ: u8 = 4;
const HAS_DATA: u8 = 0x01;
const CAN_SEND: u8 = 0x20;
const DIVISOR_LATCH: u8 = 0x80;
const EIGHT_BITS_NO_PARITY: u8 = 0x03;
const BAUD_38400: [u8; 2] = 3u16.to_le_bytes();
const FIFOS_ON_AND_EMPTY: u8 = 0xC7;
const READY_WITH_INTERRUPTS: u8 = 0x0B;

/// About 0.2 seconds. A byte takes 87 microseconds, so only a missing or broken port reaches it.
const MOST_POLLS: u32 = 200_000;

const fn register(index: u16) -> Port<u8> {
    // SAFETY: these are the registers of the first serial port, which only this module uses.
    unsafe { Port::new(0x3F8 + index) }
}

const DATA: Port<u8> = register(0);
const INTERRUPTS: Port<u8> = register(1);
const FIFO: Port<u8> = register(2);
const LINE: Port<u8> = register(3);
const MODEM: Port<u8> = register(4);
const STATUS: Port<u8> = register(5);

static IS_STUCK: AtomicBool = AtomicBool::new(false);

const MOST_WAITING: usize = 65536;
const FIFO_SIZE: usize = 16;
const NOTHING: u8 = 0;
const ROOM_FOR_INTERRUPTS: usize = 64;
const MOST_WAIT_MS: u64 = 200;

/// A program must not wait for its line to leave: a line takes 7 ms to send, and in a virtual machine each byte costs an
/// exit to the emulator. CPUs with nothing to do send what waits here, and each tick sends some when there are none.
static WAITING: [AtomicU8; MOST_WAITING] = [const { AtomicU8::new(NOTHING) }; MOST_WAITING];
static FILLED: AtomicU32 = AtomicU32::new(0);
static SENT: AtomicU32 = AtomicU32::new(0);
static IS_SENDING: AtomicBool = AtomicBool::new(false);
static SENDS_LATER: AtomicBool = AtomicBool::new(false);

pub fn start() {
    INTERRUPTS.write(0);
    LINE.write(DIVISOR_LATCH);
    DATA.write(BAUD_38400[0]);
    INTERRUPTS.write(BAUD_38400[1]);
    LINE.write(EIGHT_BITS_NO_PARITY);
    FIFO.write(FIFOS_ON_AND_EMPTY);
    MODEM.write(READY_WITH_INTERRUPTS);
}

fn can_send() -> bool {
    STATUS.read() & CAN_SEND != 0
}

/// While the port is stuck each byte costs one poll, not the whole wait.
fn send(byte: u8) {
    let polls = if IS_STUCK.load(Relaxed) { 1 } else { MOST_POLLS };
    let is_sent = (0..polls).any(|_| can_send());
    if is_sent {
        DATA.write(byte);
    }
    IS_STUCK.store(!is_sent, Relaxed);
}

fn slot(index: u32) -> &'static AtomicU8 {
    &WAITING[index as usize % MOST_WAITING]
}

fn next_waiting() -> Option<u8> {
    let byte = slot(SENT.load(Relaxed)).swap(NOTHING, AcqRel);
    (byte != NOTHING).then(|| {
        SENT.fetch_add(1, Relaxed);
        byte
    })
}

fn has_room() -> bool {
    let waiting = FILLED.load(Relaxed).wrapping_sub(SENT.load(Relaxed));
    (waiting as usize) < MOST_WAITING - ROOM_FOR_INTERRUPTS
}

pub fn put(byte: u8) {
    if !SENDS_LATER.load(Relaxed) {
        return send(byte);
    }
    if byte == NOTHING {
        return;
    }
    let is_kept = wait_for_room();
    if is_kept {
        slot(FILLED.fetch_add(1, Relaxed)).store(byte, Release);
    }
    IS_STUCK.store(!is_kept, Relaxed);
}

/// The CPU that sends may itself stand still for a while in a virtual machine, so only time tells that the port is stuck.
fn wait_for_room() -> bool {
    if has_room() {
        return true;
    }
    let most_ms = if IS_STUCK.load(Relaxed) { 0 } else { MOST_WAIT_MS };
    let is_over = timer::time_limit(most_ms, timer::cycles_per_ms());
    loop {
        fill_port();
        if has_room() {
            return true;
        }
        if is_over() {
            return false;
        }
        flush::spin();
    }
}

pub fn fill_port() -> bool {
    // A task that is stopped while it sends would keep every other CPU from sending.
    let _interrupts = NoInterrupts::new();
    if slot(SENT.load(Relaxed)).load(Relaxed) == NOTHING || IS_SENDING.swap(true, Acquire) {
        return false;
    }
    let has_room = can_send();
    if has_room {
        (0..FIFO_SIZE).map_while(|_| next_waiting()).for_each(|byte| DATA.write(byte));
    }
    IS_SENDING.store(false, Release);
    has_room
}

pub fn send_later() {
    SENDS_LATER.store(true, Relaxed);
}

/// The machine is about to stop. While another CPU sends, there can seem to be nothing left, but that CPU may also stand
/// still already.
pub fn send_all_now() {
    SENDS_LATER.store(false, Relaxed);
    take_all_waiting(send);
}

fn take_all_waiting(mut send: impl FnMut(u8)) {
    const MOST_WAIT_MS: u64 = 20;
    let is_over = timer::time_limit(MOST_WAIT_MS, timer::cycles_per_ms());
    while IS_SENDING.swap(true, Acquire) && !is_over() {
        spin_loop();
    }
    while let Some(byte) = next_waiting() {
        send(byte);
    }
    IS_SENDING.store(false, Release);
}

unsafe extern "C" fn receive(_: *mut Registers) {
    while STATUS.read() & HAS_DATA != 0 {
        input::push(DATA.read());
    }
}

pub fn receive_by_interrupt() {
    INTERRUPTS.write(HAS_DATA);
    irq_install_handler(COM1_IRQ, Some(receive));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_waits_whole_and_in_order() {
        let _turn = crate::cpu::TEST_TURN.lock();
        send_later();
        b"[ ok ] a line\0\n".iter().copied().for_each(put);
        let sent: Vec<u8> = core::iter::from_fn(next_waiting).collect();
        assert_eq!(sent, b"[ ok ] a line\n");
        assert_eq!(next_waiting(), None);
    }

    #[test]
    fn nothing_stays_behind_when_another_cpu_is_just_sending() {
        let _turn = crate::cpu::TEST_TURN.lock();
        send_later();
        b"abc".iter().copied().for_each(put);
        IS_SENDING.store(true, Relaxed);
        slot(SENT.load(Relaxed)).store(NOTHING, Relaxed);
        let sender = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(2));
            SENT.fetch_add(1, Relaxed);
            IS_SENDING.store(false, Release);
        });
        let mut sent = Vec::new();
        take_all_waiting(|byte| sent.push(byte));
        sender.join().unwrap();
        assert_eq!(sent, b"bc");
    }

    #[test]
    fn a_full_buffer_waits_for_a_cpu_that_sends_slowly() {
        let _turn = crate::cpu::TEST_TURN.lock();
        send_later();
        IS_SENDING.store(true, Relaxed);
        let most = MOST_WAITING - ROOM_FOR_INTERRUPTS;
        (0..most).for_each(|_| put(b'a'));
        let sender = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            next_waiting()
        });
        put(b'b');
        assert_eq!(sender.join().unwrap(), Some(b'a'));
        let left: Vec<u8> = core::iter::from_fn(next_waiting).collect();
        IS_SENDING.store(false, Relaxed);
        assert_eq!((left.len(), left.last()), (most, Some(&b'b')));
    }
}
