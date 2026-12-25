use core::ffi::c_int;
use core::mem::take;

use capi::export;

use crate::bindings::{fb_height, fb_pixel, fb_width, registers};
use crate::cpu;
use crate::lock::Lock;
use crate::port::Port;

const LINE: u8 = 12;
const SECOND_PIC: u8 = 2;

// SAFETY: the ports of the PS/2 controller, whose commands only this module sends.
const DATA: Port<u8> = unsafe { Port::new(0x60) };
// SAFETY: as above.
const CONTROL: Port<u8> = unsafe { Port::new(0x64) };

const HAS_DATA: u8 = 0x01;
const IS_BUSY: u8 = 0x02;
const IS_FROM_MOUSE: u8 = 0x20;
const MOST_POLLS: u32 = 100_000;
const MOST_STALE_BYTES: u32 = 16;

const READ_SETTINGS: u8 = 0x20;
const WRITE_SETTINGS: u8 = 0x60;
const ENABLE_MOUSE: u8 = 0xA8;
const TO_MOUSE: u8 = 0xD4;
const MOUSE_INTERRUPTS: u8 = 0x02;
const MOUSE_CLOCK_OFF: u8 = 0x20;

const USE_DEFAULTS: u8 = 0xF6;
const SET_RATE: u8 = 0xF3;
const IDENTIFY: u8 = 0xF2;
const SCALE_1_TO_1: u8 = 0xE6;
const SET_RESOLUTION: u8 = 0xE8;
const REPORT: u8 = 0xF4;
const EIGHT_COUNTS_PER_MM: u8 = 0x02;
const WITH_WHEEL: u8 = 0x03;

const BUTTONS: u8 = 0x07;
const IS_FIRST: u8 = 0x08;
const HAS_OVERFLOWED: u8 = 0xC0;

const BLACK: u32 = 0x00_0000;
const WHITE: u32 = 0xFF_FFFF;
const WIDTH: usize = 12;
const ARROW: [&[u8; WIDTH]; 19] = [
    b"X           ",
    b"XX          ",
    b"XOX         ",
    b"XOOX        ",
    b"XOOOX       ",
    b"XOOOOX      ",
    b"XOOOOOX     ",
    b"XOOOOOOX    ",
    b"XOOOOOOOX   ",
    b"XOOOOOOOOX  ",
    b"XOOOOOOOOOX ",
    b"XOOOOOXXXXXX",
    b"XOOXOOX     ",
    b"XOX XOOX    ",
    b"XX  XOOX    ",
    b"X    XOOX   ",
    b"     XOOX   ",
    b"      XOOX  ",
    b"      XXXX  ",
];

struct Mouse {
    x: i32,
    y: i32,
    buttons: i32,
    moved: (i32, i32),
    turned: i32,
    packet: [u8; 4],
    received: usize,
    has_wheel: bool,
}

static MOUSE: Lock<Mouse> = Lock::new(Mouse::new());

impl Mouse {
    const fn new() -> Self {
        Self { x: 0, y: 0, buttons: 0, moved: (0, 0), turned: 0, packet: [0; 4], received: 0, has_wheel: false }
    }

    fn put_at(&mut self, x: i32, y: i32, (width, height): (i32, i32)) {
        self.x = x.max(0).min(width - 1);
        self.y = y.max(0).min(height - 1);
    }

    fn receive(&mut self, byte: u8, screen: (i32, i32)) {
        if self.received == 0 && byte & IS_FIRST == 0 {
            return;
        }
        self.packet[self.received] = byte;
        self.received += 1;
        if self.received == if self.has_wheel { 4 } else { 3 } {
            self.received = 0;
            self.use_packet(screen);
        }
    }

    fn use_packet(&mut self, screen: (i32, i32)) {
        let [state, x, y, wheel] = self.packet;
        self.buttons = (state & BUTTONS).into();
        if self.has_wheel {
            self.turned += i32::from((wheel << 4).cast_signed() >> 4);
        }
        if state & HAS_OVERFLOWED != 0 {
            return;
        }
        let state = i32::from(state);
        let (right, up) = (i32::from(x) - (state << 4 & 0x100), i32::from(y) - (state << 3 & 0x100));
        self.moved.0 += right;
        self.moved.1 += up;
        self.put_at(self.x + right, self.y - up, screen);
    }
}

fn screen() -> (i32, i32) {
    // SAFETY: only reads the size of the screen.
    unsafe { (fb_width(), fb_height()) }
}

fn wait_until(is_ready: impl Fn(u8) -> bool) -> bool {
    (0..MOST_POLLS).any(|_| is_ready(CONTROL.read()))
}

fn command(byte: u8) {
    wait_until(|status| status & IS_BUSY == 0);
    CONTROL.write(byte);
}

fn send(byte: u8) {
    wait_until(|status| status & IS_BUSY == 0);
    DATA.write(byte);
}

fn answer() -> Option<u8> {
    wait_until(|status| status & HAS_DATA != 0).then(|| DATA.read())
}

fn tell_mouse(bytes: &[u8]) {
    for &byte in bytes {
        command(TO_MOUSE);
        send(byte);
        answer();
    }
}

/// A mouse only says that it has a wheel after this sequence of rates.
fn has_wheel() -> bool {
    tell_mouse(&[SET_RATE, 200, SET_RATE, 100, SET_RATE, 80, IDENTIFY]);
    answer() == Some(WITH_WHEEL)
}

fn start() {
    for _ in 0..MOST_STALE_BYTES {
        if CONTROL.read() & HAS_DATA == 0 {
            break;
        }
        DATA.read();
    }
    command(ENABLE_MOUSE);
    command(READ_SETTINGS);
    let settings = (answer().unwrap_or(0) | MOUSE_INTERRUPTS) & !MOUSE_CLOCK_OFF;
    command(WRITE_SETTINGS);
    send(settings);
    tell_mouse(&[USE_DEFAULTS]);
    let has_wheel = has_wheel();
    tell_mouse(&[SCALE_1_TO_1, SET_RESOLUTION, EIGHT_COUNTS_PER_MM, SET_RATE, 60, REPORT]);
    let (width, height) = screen();
    *MOUSE.lock() = Mouse { x: width / 2, y: height / 2, has_wheel, ..Mouse::new() };
    cpu::unmask_line(SECOND_PIC);
    cpu::install_line(LINE, Some(receive));
    cpu::move_isa_line_to_io_apic(LINE);
}

unsafe extern "C" fn receive(_: *mut registers) {
    if CONTROL.read() & IS_FROM_MOUSE != 0 {
        MOUSE.lock().receive(DATA.read(), screen());
    }
}

fn arrow() -> impl Iterator<Item = (i32, i32, u32)> {
    ARROW.iter().zip(0..).flat_map(|(row, y)| {
        row.iter().zip(0..).filter_map(move |(&dot, x)| match dot {
            b'X' => Some((x, y, BLACK)),
            b'O' => Some((x, y, WHITE)),
            _ => None,
        })
    })
}

export! {
    fn mouse_init() { start() }
    fn mouse_x() -> c_int { MOUSE.lock().x }
    fn mouse_y() -> c_int { MOUSE.lock().y }
    fn mouse_buttons() -> c_int { MOUSE.lock().buttons }
    fn mouse_read_wheel() -> c_int { take(&mut MOUSE.lock().turned) }
    fn mouse_add_wheel(by: c_int) { MOUSE.lock().turned += by }
    fn mouse_set_abs(x: c_int, y: c_int, buttons: c_int) {
        let screen = screen();
        let mut mouse = MOUSE.lock();
        mouse.put_at(x, y, screen);
        mouse.buttons = buttons;
    }
    fn mouse_cursor_w() -> c_int { WIDTH as c_int }
    fn mouse_cursor_h() -> c_int { ARROW.len() as c_int }
    fn mouse_paint_at(x: c_int, y: c_int) {
        for (right, down, colour) in arrow() {
            // SAFETY: the framebuffer leaves out what is not on the screen.
            unsafe { fb_pixel(x + right, y + down, colour) };
        }
    }
}

export! {
    unsafe fn mouse_read_rel(x: *mut c_int, y: *mut c_int) {
        let moved = take(&mut MOUSE.lock().moved);
        if let Some(x) = x.as_mut() {
            *x = moved.0;
        }
        if let Some(y) = y.as_mut() {
            *y = moved.1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn packets_move_the_pointer_as_in_the_c() {
        const SCREEN: (i32, i32) = (640, 480);
        let mut recording = Recording::open("pointer");
        let mut rng = Rng::new(12);
        for has_wheel in [false, true] {
            let mut mouse = Mouse { has_wheel, ..Mouse::new() };
            let mut fold = Fold::default();
            for _ in 0..20_000 {
                match rng.below(40) {
                    0 => mouse.put_at(rng.below(900) as i32 - 100, rng.below(700) as i32 - 100, SCREEN),
                    1 => {
                        let (right, up) = take(&mut mouse.moved);
                        [right, up, take(&mut mouse.turned)].into_iter().for_each(|number| fold.number(number));
                    }
                    _ => mouse.receive(rng.byte(), SCREEN),
                }
                [mouse.x, mouse.y, mouse.buttons].into_iter().for_each(|number| fold.number(number));
            }
            recording.check_fold(if has_wheel { "with a wheel" } else { "without a wheel" }, &mut fold);
        }
        let mut fold = Fold::default();
        for (x, y, colour) in arrow() {
            fold.number(x);
            fold.number(y);
            fold.number(colour);
        }
        recording.check_fold("arrow", &mut fold);
        recording.finish();
    }
}
