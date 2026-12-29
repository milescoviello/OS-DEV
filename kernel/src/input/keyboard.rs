use core::mem::take;

use super::controller::{CONTROLLER, Source};
use super::key;
use crate::audio::volume;
use crate::cpu::Registers;
use crate::cpu::install_line;
use crate::lock::Lock;

const LINE: u8 = 1;

const EXTENDED: u8 = 0xE0;
const RELEASED: u8 = 0x80;
const EVENT_RELEASED: u16 = 0x100;
const EVENT_EXTENDED: u16 = 0x200;

const TAB: u8 = 0x0F;
const CONTROL: u8 = 0x1D;
const LEFT_SHIFT: u8 = 0x2A;
const RIGHT_SHIFT: u8 = 0x36;
const F1: u8 = 0x3B;
const F10: u8 = 0x44;
const F11: u8 = 0x57;
const F12: u8 = 0x58;

const PLAIN: &[u8; 58] = b"\0\x1B1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 58] = b"\0\x1B!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

struct Keyboard {
    has_prefix: bool,
    has_shift: bool,
    has_control: bool,
}

struct Stroke {
    event: u16,
    character: Option<u8>,
}

fn extended(code: u8) -> Option<u8> {
    Some(match code {
        0x47 => key::HOME,
        0x48 => key::UP,
        0x49 => key::PAGE_UP,
        0x4B => key::LEFT,
        0x4D => key::RIGHT,
        0x4F => key::END,
        0x50 => key::DOWN,
        0x51 => key::PAGE_DOWN,
        0x53 => key::DELETE,
        _ => return None,
    })
}

impl Keyboard {
    fn character(&self, code: u8) -> Option<u8> {
        match code {
            F1..=F10 => Some(key::F1_TO_F12[usize::from(code - F1)]),
            F11..=F12 => Some(key::F1_TO_F12[usize::from(code - F11) + 10]),
            TAB if self.has_shift => Some(key::BACK_TAB),
            _ => {
                let characters = if self.has_shift { SHIFTED } else { PLAIN };
                let character = *characters.get(usize::from(code))?;
                Some(if self.has_control { key::with_control(character) } else { character }).filter(|&key| key != 0)
            }
        }
    }

    fn receive(&mut self, byte: u8) -> Option<Stroke> {
        if byte == EXTENDED {
            self.has_prefix = true;
            return None;
        }
        let is_extended = take(&mut self.has_prefix);
        let (code, is_pressed) = (byte & !RELEASED, byte & RELEASED == 0);
        let event = u16::from(code)
            | if is_pressed { 0 } else { EVENT_RELEASED }
            | if is_extended { EVENT_EXTENDED } else { 0 };
        let character = match code {
            _ if is_extended => extended(code),
            LEFT_SHIFT | RIGHT_SHIFT => {
                self.has_shift = is_pressed;
                None
            }
            CONTROL => {
                self.has_control = is_pressed;
                None
            }
            _ => self.character(code),
        };
        Some(Stroke { event, character: character.filter(|_| is_pressed) })
    }
}

static KEYBOARD: Lock<Keyboard> = Lock::new(Keyboard { has_prefix: false, has_shift: false, has_control: false });

fn change_volume(event: u16) {
    const MUTE: u16 = EVENT_EXTENDED | 0x20;
    const LOWER: u16 = EVENT_EXTENDED | 0x2E;
    const RAISE: u16 = EVENT_EXTENDED | 0x30;
    match event {
        MUTE => volume::mute(!volume::is_muted()),
        LOWER => volume::lower(),
        RAISE => volume::raise(),
        _ => {}
    }
}

pub fn take_byte(byte: u8) {
    let stroke = KEYBOARD.lock().receive(byte);
    if let Some(stroke) = stroke {
        change_volume(stroke.event);
        super::push_event(stroke.event);
        stroke.character.into_iter().for_each(super::push_from_keyboard);
    }
}

unsafe extern "C" fn receive(_: *mut Registers) {
    let byte = CONTROLLER.lock().byte_from(Source::Keyboard);
    byte.into_iter().for_each(take_byte);
}

pub fn start() {
    install_line(LINE, Some(receive));
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn keys_give_the_events_and_characters_of_the_c() {
        let mut recording = Recording::open("keys");
        let mut keyboard = Keyboard { has_prefix: false, has_shift: false, has_control: false };
        let mut rng = Rng::new(35);
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..2000 {
                let byte = match rng.below(8) {
                    0 => EXTENDED,
                    1 => rng.pick(&[LEFT_SHIFT, RIGHT_SHIFT, CONTROL]) | rng.pick(&[0, RELEASED]),
                    2..=4 => rng.below(0x60) as u8,
                    _ => rng.byte(),
                };
                let stroke = keyboard.receive(byte);
                fold.number(stroke.as_ref().map_or(-1, |stroke| stroke.event.into()));
                fold.number(stroke.and_then(|stroke| stroke.character).map_or(-1, i64::from));
            }
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
