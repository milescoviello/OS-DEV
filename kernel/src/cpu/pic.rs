use capi::export;

use crate::port::Port;

pub const FIRST_VECTOR: usize = 0x20;

const LINES_EACH: u8 = 8;
const START: u8 = 0x11;
const X86_MODE: u8 = 0x01;
const END_OF_INTERRUPT: u8 = 0x20;
const SECOND_CHIP_ON_LINE_2: [u8; 2] = [1 << 2, 2];

struct Chip {
    command: Port<u8>,
    data: Port<u8>,
}

const fn chip(command: u16) -> Chip {
    // SAFETY: these are the two interrupt controllers, which only this module uses.
    unsafe { Chip { command: Port::new(command), data: Port::new(command + 1) } }
}

const FIRST: Chip = chip(0x20);
const SECOND: Chip = chip(0xA0);

// SAFETY: nothing listens on this port.
const UNUSED: Port<u8> = unsafe { Port::new(0x80) };

/// The chip needs about a microsecond after each step, which is what a write to an unused port takes.
fn write_slowly(port: &Port<u8>, value: u8) {
    port.write(value);
    UNUSED.write(0);
}

pub fn start() {
    for (chip, wiring, vector) in [
        (FIRST, SECOND_CHIP_ON_LINE_2[0], FIRST_VECTOR as u8),
        (SECOND, SECOND_CHIP_ON_LINE_2[1], FIRST_VECTOR as u8 + LINES_EACH),
    ] {
        write_slowly(&chip.command, START);
        [vector, wiring, X86_MODE].iter().for_each(|&step| write_slowly(&chip.data, step));
        chip.data.write(0xFF);
    }
}

pub fn acknowledge(line: u8) {
    if line >= LINES_EACH {
        SECOND.command.write(END_OF_INTERRUPT);
    }
    FIRST.command.write(END_OF_INTERRUPT);
}

fn change_mask(line: u8, change: impl Fn(u8, u8) -> u8) {
    let chip = if line < LINES_EACH { FIRST } else { SECOND };
    chip.data.write(change(chip.data.read(), 1 << (line % LINES_EACH)));
}

pub fn mask(line: u8) {
    change_mask(line, |masked, bit| masked | bit);
}

pub fn unmask(line: u8) {
    change_mask(line, |masked, bit| masked & !bit);
}

export! {
    fn pic_mask(line: u8) { mask(line) }
    fn pic_unmask(line: u8) { unmask(line) }
}
