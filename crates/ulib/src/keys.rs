use crate::calls::ask;
use abi::{SYS_getkbevent, SYS_mouse, SYS_mouse_rel, SYS_pollkey, SYS_setkbmode, SYS_wheel};

pub const UP: u8 = 0x11;
pub const DOWN: u8 = 0x12;
pub const LEFT: u8 = 0x13;
pub const RIGHT: u8 = 0x14;
pub const PAGE_UP: u8 = 0x15;
pub const PAGE_DOWN: u8 = 0x16;
pub const BACK: u8 = 8;
pub const TAB: u8 = b'\t';
pub const ENTER: u8 = b'\n';
pub const ESCAPE: u8 = 27;
pub const DELETE: u8 = 127;

pub fn poll_key() -> Option<u8> {
    u8::try_from(ask(SYS_pollkey, [])).ok()
}

pub fn wants_another_game() -> bool {
    const LOOK_AGAIN_MS: u32 = 50;
    loop {
        if let Some(key) = poll_key() {
            return key != b'q';
        }
        crate::sleep_ms(LOOK_AGAIN_MS);
    }
}

pub fn wait_for_key() -> u8 {
    const LOOK_AGAIN_MS: u32 = 20;
    loop {
        if let Some(key) = poll_key() {
            return key;
        }
        crate::sleep_ms(LOOK_AGAIN_MS);
    }
}

pub fn pressed() -> impl Iterator<Item = u8> {
    core::iter::from_fn(poll_key)
}

pub mod place {
    pub const ESCAPE: u8 = 0x01;
    pub const W: u8 = 0x11;
    pub const R: u8 = 0x13;
    pub const A: u8 = 0x1E;
    pub const S: u8 = 0x1F;
    pub const D: u8 = 0x20;
    pub const ENTER: u8 = 0x1C;
    pub const LEFT_SHIFT: u8 = 0x2A;
    pub const Z: u8 = 0x2C;
    pub const X: u8 = 0x2D;
    pub const RIGHT_SHIFT: u8 = 0x36;
    pub const SPACE: u8 = 0x39;
    pub const UP: u8 = 0x48;
    pub const LEFT: u8 = 0x4B;
    pub const RIGHT: u8 = 0x4D;
    pub const DOWN: u8 = 0x50;
}

#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub place: u8,
    pub is_down: bool,
}

pub struct RawKeys(());

impl RawKeys {
    pub fn take() -> Self {
        ask(SYS_setkbmode, [1]);
        Self(())
    }

    pub fn events(&self) -> impl Iterator<Item = KeyEvent> {
        const IS_RELEASED: i64 = 0x100;
        core::iter::from_fn(|| {
            let event = Some(ask(SYS_getkbevent, [])).filter(|&event| event >= 0)?;
            Some(KeyEvent { place: event as u8 & 0x7F, is_down: event & IS_RELEASED == 0 })
        })
    }
}

impl Drop for RawKeys {
    fn drop(&mut self) {
        ask(SYS_setkbmode, [0]);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mouse {
    pub x: i32,
    pub y: i32,
    pub is_left_down: bool,
    pub is_right_down: bool,
    pub is_middle_down: bool,
}

pub fn mouse() -> Mouse {
    let state = ask(SYS_mouse, []);
    let buttons = state >> 32;
    Mouse {
        x: (state as i16).into(),
        y: ((state >> 16) as i16).into(),
        is_left_down: buttons & 1 != 0,
        is_right_down: buttons & 2 != 0,
        is_middle_down: buttons & 4 != 0,
    }
}

#[derive(Default)]
pub struct Clicks {
    was_down: bool,
}

impl Clicks {
    pub fn poll(&mut self) -> Option<[i32; 2]> {
        let Mouse { x, y, is_left_down, .. } = mouse();
        let is_new = is_left_down && !self.was_down;
        self.was_down = is_left_down;
        (is_new && x >= 0).then_some([x, y])
    }
}

pub fn wheel_turns_up() -> i32 {
    ask(SYS_wheel, []) as i32
}

pub fn mouse_moves() -> [i32; 2] {
    let moves = ask(SYS_mouse_rel, []);
    [moves as i32, (moves >> 32) as i32]
}
