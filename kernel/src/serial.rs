use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use capi::export;

use crate::bindings::{input_push, irq_install_handler, registers};
use crate::port::Port;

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
pub fn put(byte: u8) {
    let polls = if IS_STUCK.load(Relaxed) { 1 } else { MOST_POLLS };
    let is_sent = (0..polls).any(|_| can_send());
    if is_sent {
        DATA.write(byte);
    }
    IS_STUCK.store(!is_sent, Relaxed);
}

unsafe extern "C" fn receive(_: *mut registers) {
    while STATUS.read() & HAS_DATA != 0 {
        // SAFETY: takes a plain byte.
        unsafe { input_push(DATA.read().cast_signed()) };
    }
}

export! {
    fn serial_enable_rx_irq() {
        INTERRUPTS.write(HAS_DATA);
        // SAFETY: the handler stays for as long as the kernel runs.
        unsafe { irq_install_handler(COM1_IRQ, Some(receive)) };
    }
}
