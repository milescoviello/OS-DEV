use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use capi::export;

use super::segments::KERNEL_DATA;
use crate::bindings::registers;
use crate::lock::Lock;
use crate::port::Port;

const HAS_DATA: u8 = 0x01;
const CAN_SEND: u8 = 0x20;
const PACKET: usize = 2200;
const BREAKPOINTS: usize = 32;
const BREAK: u8 = 0xCC;
const SINGLE_STEP: u64 = 1 << 8;
const FLAGS_KEPT: u64 = 0x0CD5;
const FLAGS_SET: u64 = 0x202;

static IS_ARMED: AtomicBool = AtomicBool::new(false);

const fn register(index: u16) -> Port<u8> {
    // SAFETY: these are the registers of the second serial port, which only this module uses.
    unsafe { Port::new(0x2F8 + index) }
}

struct Serial;

impl Serial {
    fn start() {
        for (index, value) in [(1, 0x00), (3, 0x80), (0, 0x03), (1, 0x00), (3, 0x03), (2, 0xC7), (4, 0x0B)] {
            register(index).write(value);
        }
    }

    fn wait(status: u8) {
        while register(5).read() & status == 0 {
            core::hint::spin_loop();
        }
    }

    fn get() -> u8 {
        Self::wait(HAS_DATA);
        register(0).read()
    }

    fn put(byte: u8) {
        Self::wait(CAN_SEND);
        register(0).write(byte);
    }
}

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.bytes().for_each(Self::put);
        Ok(())
    }
}

struct Text {
    bytes: [u8; PACKET],
    len: usize,
}

impl Text {
    const EMPTY: Self = Self { bytes: [0; PACKET], len: 0 };

    fn set(&mut self, text: &str) {
        self.len = 0;
        let _ = self.write_str(text);
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn put_low_first(&mut self, value: u64, bytes: usize) {
        for byte in &value.to_le_bytes()[..bytes] {
            let _ = write!(self, "{byte:02x}");
        }
    }
}

impl Write for Text {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = self.bytes.get_mut(self.len..self.len + text.len()).ok_or(fmt::Error)?;
        room.copy_from_slice(text.as_bytes());
        self.len += text.len();
        Ok(())
    }
}

fn digit(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

fn number(text: &[u8]) -> Option<u64> {
    if text.is_empty() {
        return None;
    }
    text.iter().try_fold(0u64, |value, &byte| Some(value << 4 | u64::from(digit(byte)?)))
}

fn split(text: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let middle = text.iter().position(|&byte| byte == at)?;
    Some((&text[..middle], &text[middle + 1..]))
}

fn bytes(text: &[u8]) -> impl Iterator<Item = Option<u8>> {
    text.as_chunks::<2>().0.iter().map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?))
}

/// The kernel's own memory only: the space between holds devices and nothing at all, where a read can hang.
fn is_readable(address: u64) -> bool {
    (0x1000..0x1_0000_0000).contains(&address) || address >= 0xFFFF_8000_0000_0000
}

fn read_byte(address: u64) -> Option<u8> {
    let at = core::ptr::with_exposed_provenance::<u8>(address as usize);
    // SAFETY: the debugger asked for it, and the address is in the kernel's memory.
    is_readable(address).then(|| unsafe { at.read_volatile() })
}

fn write_byte(address: u64, value: u8) -> Option<()> {
    let at = core::ptr::with_exposed_provenance_mut::<u8>(address as usize);
    // SAFETY: as in `read_byte`; what the write breaks is the choice of whoever uses the debugger.
    is_readable(address).then(|| unsafe { at.write_volatile(value) })
}

fn reply(command: &[u8], out: &mut Text, registers: &registers, read: impl Fn(u64) -> Option<u8>) {
    out.set("");
    match command {
        [b'?', ..] => out.set("S05"),
        [b'g', ..] => put_registers(registers, out),
        [b'm', range @ ..] => {
            let Some((start, len)) = split(range, b',').and_then(|(start, len)| Some((number(start)?, number(len)?)))
            else {
                return out.set("E01");
            };
            let len = len.min((PACKET as u64 - 1) / 2);
            for address in (0..len).map(|offset| start.wrapping_add(offset)) {
                match read(address) {
                    Some(byte) => out.put_low_first(byte.into(), 1),
                    None if out.len == 0 => return out.set("E0e"),
                    None => return,
                }
            }
        }
        _ => {}
    }
}

fn put_registers(r: &registers, out: &mut Text) {
    for value in [
        r.rax, r.rbx, r.rcx, r.rdx, r.rsi, r.rdi, r.rbp, r.rsp, r.r8, r.r9, r.r10, r.r11, r.r12, r.r13, r.r14, r.r15,
        r.rip,
    ] {
        out.put_low_first(value, 8);
    }
    let data = KERNEL_DATA.into();
    [r.rflags, r.cs, r.ss, data, data, 0, 0].iter().for_each(|&value| out.put_low_first(value, 4));
}

fn set_registers(text: &[u8], r: &mut registers) {
    let mut bytes = bytes(text).map_while(|byte| byte);
    let mut next = |len| (0..len).fold(0, |value, at| value | u64::from(bytes.next().unwrap_or(0)) << (8 * at));
    for register in [
        &mut r.rax, &mut r.rbx, &mut r.rcx, &mut r.rdx, &mut r.rsi, &mut r.rdi, &mut r.rbp, &mut r.rsp, &mut r.r8,
        &mut r.r9, &mut r.r10, &mut r.r11, &mut r.r12, &mut r.r13, &mut r.r14, &mut r.r15, &mut r.rip,
    ] {
        *register = next(8);
    }
    r.rflags = next(4) & FLAGS_KEPT | FLAGS_SET;
}

fn write_memory(text: &[u8]) -> Option<()> {
    let (start, rest) = split(text, b',')?;
    let (len, data) = split(rest, b':')?;
    let (start, len) = (number(start)?, number(len)? as usize);
    let mut data = bytes(data);
    (0..len).try_for_each(|offset| write_byte(start.wrapping_add(offset as u64), data.next()??))
}

struct Breakpoint {
    address: u64,
    original: u8,
}

struct Breakpoints([Option<Breakpoint>; BREAKPOINTS]);

impl Breakpoints {
    fn has(&self, address: u64) -> bool {
        self.0.iter().flatten().any(|breakpoint| breakpoint.address == address)
    }

    fn set(&mut self, address: u64) -> Option<()> {
        if self.has(address) {
            return Some(());
        }
        let free = self.0.iter_mut().find(|breakpoint| breakpoint.is_none())?;
        let original = read_byte(address)?;
        write_byte(address, BREAK)?;
        *free = Some(Breakpoint { address, original });
        Some(())
    }

    fn clear(&mut self, address: u64) {
        for slot in &mut self.0 {
            if let Some(breakpoint) = slot.take_if(|breakpoint| breakpoint.address == address) {
                write_byte(address, breakpoint.original);
            }
        }
    }
}

fn receive(packet: &mut Text) {
    while Serial::get() != b'$' {}
    packet.len = 0;
    loop {
        let byte = Serial::get();
        if byte == b'#' || packet.len == PACKET {
            break;
        }
        packet.bytes[packet.len] = byte;
        packet.len += 1;
    }
    Serial::get();
    Serial::get();
    Serial::put(b'+');
}

fn send(answer: &[u8]) {
    let sum = answer.iter().fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    Serial::put(b'$');
    answer.iter().for_each(|&byte| Serial::put(byte));
    let _ = write!(Serial, "#{sum:02x}");
    Serial::get();
}

fn send_result(result: Option<()>) {
    send(if result.is_some() { b"OK" } else { b"E01" });
}

struct Stub {
    is_started: bool,
    is_running: bool,
    breakpoints: Breakpoints,
    packet: Text,
    answer: Text,
}

static STUB: Lock<Stub> = Lock::new(Stub {
    is_started: false,
    is_running: false,
    breakpoints: Breakpoints([const { None }; BREAKPOINTS]),
    packet: Text::EMPTY,
    answer: Text::EMPTY,
});

impl Stub {
    fn serve(&mut self, registers: &mut registers) {
        if !self.is_started {
            Serial::start();
            self.is_started = true;
        }
        let before = registers.rip.wrapping_sub(1);
        if self.breakpoints.has(before) {
            registers.rip = before;
        }
        if core::mem::take(&mut self.is_running) {
            send(b"S05");
        }
        loop {
            receive(&mut self.packet);
            match self.packet.as_bytes() {
                [kind @ (b'Z' | b'z'), b'0', place @ ..] => {
                    let place = place.strip_prefix(b",").unwrap_or(place);
                    let address = split(place, b',').and_then(|(address, _)| number(address)).unwrap_or(0);
                    send_result(if *kind == b'Z' {
                        self.breakpoints.set(address)
                    } else {
                        self.breakpoints.clear(address);
                        Some(())
                    });
                }
                [b'G', values @ ..] => {
                    set_registers(values, registers);
                    send_result(Some(()));
                }
                [b'M', range @ ..] => send_result(write_memory(range)),
                [step @ (b's' | b'c'), ..] => {
                    if *step == b's' {
                        registers.rflags |= SINGLE_STEP;
                    }
                    self.is_running = true;
                    return;
                }
                [b'D', ..] => return send_result(Some(())),
                [b'k', ..] => return,
                command => {
                    reply(command, &mut self.answer, registers, read_byte);
                    send(self.answer.as_bytes());
                }
            }
        }
    }
}

pub fn is_armed() -> bool {
    IS_ARMED.load(Relaxed)
}

pub fn serve(registers: &mut registers) {
    STUB.lock().serve(registers);
}

export! {
    fn gdbstub_arm() { IS_ARMED.store(true, Relaxed) }
    fn gdbstub_armed() -> core::ffi::c_int { is_armed().into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(command: &[u8], registers: &registers) -> String {
        let mut out = Text::EMPTY;
        reply(command, &mut out, registers, |address| (address < 0x1010).then_some(address as u8));
        String::from_utf8(out.as_bytes().to_vec()).expect("text")
    }

    #[test]
    fn registers_come_back_as_they_were_sent() {
        // SAFETY: the structure is plain numbers.
        let empty = || unsafe { core::mem::zeroed::<registers>() };
        let sent = registers { rax: 0x0123_4567_89AB_CDEF, rsp: 7, r15: !0, rip: 0x4000, rflags: 0x246, ..empty() };
        let text = answer(b"g", &sent);
        assert_eq!((text.len(), &text[..16]), (2 * (17 * 8 + 7 * 4), "efcdab8967452301"));
        let mut received = empty();
        set_registers(text.as_bytes(), &mut received);
        assert_eq!((received.rax, received.rsp, received.r15), (sent.rax, sent.rsp, sent.r15));
        assert_eq!((received.rip, received.rflags), (sent.rip, 0x246));
    }

    #[test]
    fn memory_is_read_up_to_the_first_address_that_cannot_be_read() {
        // SAFETY: the structure is plain numbers.
        let registers = unsafe { core::mem::zeroed() };
        assert_eq!(answer(b"m100e,8", &registers), "0e0f");
        assert_eq!(answer(b"m2000,1", &registers), "E0e");
        assert_eq!(answer(b"m,1", &registers), "E01");
        assert_eq!(answer(b"?", &registers), "S05");
        assert_eq!(answer(b"qSupported", &registers), "");
    }
}
