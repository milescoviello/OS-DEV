use core::mem::take;

use draw::Surface;

use super::controller::{CONTROLLER, Source};
use super::touchpad::{self, Action, Hand, Packets, Wire};
use crate::cpu;
use crate::cpu::Registers;
use crate::display;
use crate::lock::Lock;
use crate::{log, timer};

const LINE: u8 = 12;
const SECOND_PIC: u8 = 2;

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
const SCALE_2_TO_1: u8 = 0xE7;
const READ_STATE: u8 = 0xE9;
const STREAM: u8 = 0xEA;
const END_ECHO: u8 = 0xEC;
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

    fn receive(&mut self, byte: u8, screen: (i32, i32)) -> bool {
        if self.received == 0 && byte & IS_FIRST == 0 {
            return false;
        }
        self.packet[self.received] = byte;
        self.received += 1;
        let is_whole = self.received == if self.has_wheel { 4 } else { 3 };
        if is_whole {
            self.received = 0;
            self.use_packet(screen);
        }
        is_whole
    }

    fn use_packet(&mut self, screen: (i32, i32)) {
        let [state, x, y, wheel] = self.packet;
        self.buttons = (state & BUTTONS).into();
        if self.has_wheel {
            // A PS/2 mouse counts turns towards the hand, and one with USB those away from it.
            self.turned -= i32::from((wheel << 4).cast_signed() >> 4);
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

pub fn screen() -> (i32, i32) {
    display::size().map(|size| size as i32).into()
}

pub fn put_at(x: i32, y: i32, buttons: i32) {
    let screen = screen();
    let mut mouse = MOUSE.lock();
    let before = (mouse.x, mouse.y);
    mouse.put_at(x, y, screen);
    mouse.moved.0 += mouse.x - before.0;
    mouse.moved.1 += before.1 - mouse.y;
    mouse.buttons = buttons;
}

pub fn move_by(right: i32, down: i32, buttons: Option<i32>) {
    let screen = screen();
    {
        let mut mouse = MOUSE.lock();
        mouse.moved.0 += right;
        mouse.moved.1 -= down;
        let (x, y) = (mouse.x.saturating_add(right), mouse.y.saturating_add(down));
        mouse.put_at(x, y, screen);
        mouse.buttons = buttons.unwrap_or(mouse.buttons);
    }
    crate::desktop::wake();
}

pub fn turn_wheel(up: i32) {
    MOUSE.lock().turned += up;
}

fn tell_mouse(bytes: &[u8]) {
    for &byte in bytes {
        let mut controller = CONTROLLER.lock();
        controller.command(TO_MOUSE);
        controller.send(byte);
        controller.answer();
    }
}

/// A mouse only says that it has a wheel after this sequence of rates.
fn has_wheel() -> bool {
    tell_mouse(&[SET_RATE, 200, SET_RATE, 100, SET_RATE, 80, IDENTIFY]);
    CONTROLLER.lock().answer() == Some(WITH_WHEEL)
}

/// Touchpads that pose as a mouse say what they are after the same command three times.
fn report_after(command: u8) -> [u8; 3] {
    tell_mouse(&[SET_RESOLUTION, 0, command, command, command]);
    Port.state()
}

struct Port;

impl Wire for Port {
    fn tell(&mut self, bytes: &[u8]) {
        tell_mouse(bytes);
    }

    fn state(&mut self) -> [u8; 3] {
        tell_mouse(&[READ_STATE]);
        [(); 3].map(|()| CONTROLLER.lock().answer().unwrap_or(0))
    }

    fn identify(&mut self) {
        tell_mouse(&[IDENTIFY]);
        CONTROLLER.lock().answer();
    }
}

fn start_touchpad() -> bool {
    let [model, firmware] = [SCALE_2_TO_1, END_ECHO].map(report_after);
    tell_mouse(&[STREAM, USE_DEFAULTS]);
    let is_touchpad = touchpad::start(&mut Port, model, firmware);
    let kind = if is_touchpad { "a touchpad that reports places" } else { "a mouse" };
    log!("[mouse] {model:02x?} {firmware:02x?}: {kind}");
    if is_touchpad {
        *TOUCHPAD.lock() = Some(Touchpad::default());
    }
    is_touchpad
}

fn turn_on() {
    let mut controller = CONTROLLER.lock();
    controller.drop_waiting();
    controller.command(ENABLE_MOUSE);
    let settings = controller.ask(READ_SETTINGS).unwrap_or(0);
    controller.command(WRITE_SETTINGS);
    controller.send((settings | MOUSE_INTERRUPTS) & !MOUSE_CLOCK_OFF);
}

pub fn start() {
    turn_on();
    tell_mouse(&[USE_DEFAULTS]);
    let is_touchpad = start_touchpad();
    let has_wheel = !is_touchpad && has_wheel();
    if !is_touchpad {
        tell_mouse(&[SCALE_1_TO_1, SET_RESOLUTION, EIGHT_COUNTS_PER_MM, SET_RATE, 60]);
    }
    tell_mouse(&[REPORT]);
    let (width, height) = screen();
    *MOUSE.lock() = Mouse { x: width / 2, y: height / 2, has_wheel, ..Mouse::new() };
    cpu::unmask_line(SECOND_PIC);
    cpu::install_line(LINE, Some(receive));
    cpu::move_isa_line_to_io_apic(LINE);
}

#[derive(Default)]
struct Touchpad {
    packets: Packets,
    hand: Hand,
    buttons: i32,
}

static TOUCHPAD: Lock<Option<Touchpad>> = Lock::new(None);

impl Touchpad {
    fn act(&mut self, action: Action) {
        turn_wheel(action.turned_up);
        if (action.right, action.down, action.turned_up) != (0, 0, 0) || action.buttons != self.buttons {
            self.buttons = action.buttons;
            move_by(action.right, action.down, Some(action.buttons));
        }
    }
}

pub fn tick() {
    if let Some(touchpad) = &mut *TOUCHPAD.lock()
        && touchpad.hand.is_tap_over(timer::ms())
    {
        touchpad.act(Action::default());
    }
}

unsafe extern "C" fn receive(_: *mut Registers) {
    let Some(byte) = CONTROLLER.lock().byte_from(Source::Mouse) else { return };
    if let Some(touchpad) = &mut *TOUCHPAD.lock() {
        if let Some(touch) = touchpad.packets.receive(byte) {
            let action = touchpad.hand.feel(&touch, timer::ms());
            touchpad.act(action);
        }
        if !touchpad.packets.are_of_a_mouse() {
            return;
        }
    }
    *TOUCHPAD.lock() = None;
    if MOUSE.lock().receive(byte, screen()) {
        crate::desktop::wake();
    }
}

pub const CURSOR_SIZE: [i32; 2] = [WIDTH as i32, ARROW.len() as i32];

fn arrow() -> impl Iterator<Item = (i32, i32, u32)> {
    ARROW.iter().zip(0..).flat_map(|(row, y)| {
        row.iter().zip(0..).filter_map(move |(&dot, x)| match dot {
            b'X' => Some((x, y, BLACK)),
            b'O' => Some((x, y, WHITE)),
            _ => None,
        })
    })
}

pub fn place_and_buttons() -> (i32, i32, i32) {
    let mouse = MOUSE.lock();
    (mouse.x, mouse.y, mouse.buttons)
}

pub fn take_movement() -> (i32, i32) {
    take(&mut MOUSE.lock().moved)
}

pub fn take_wheel_turns() -> i32 {
    take(&mut MOUSE.lock().turned)
}

pub fn draw(surface: &mut Surface, x: i32, y: i32) {
    arrow().for_each(|(right, down, color)| surface.set_pixel(x + right, y + down, color));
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
                        [right, up, -take(&mut mouse.turned)].into_iter().for_each(|number| fold.number(number));
                    }
                    _ => _ = mouse.receive(rng.byte(), SCREEN),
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
