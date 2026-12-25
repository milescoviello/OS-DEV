use core::ffi::c_int;

use capi::export;
use usb::Data;
use usb::descriptor::{BOOT_KEYBOARD, Transfer};
use usb::request;

use super::uhci::{Reports, first_device};
use super::{Found, Host, UHCI};
use crate::input::{self, key};
use crate::lock::TaskLock;
use crate::log;
use crate::task::sleep_ms;

const CONTROL: u8 = 0x11;
const SHIFT: u8 = 0x22;
const ALT: u8 = 0x44;
const SYSTEM: u8 = 0x88;
const RELEASED: u16 = 0x100;
const TOO_MANY_KEYS: u8 = 0x01;
const SHORTEST: usize = 3;

const PLAIN: &[u8; 0x65] = b"\0\0\0\0abcdefghijklmnopqrstuvwxyz1234567890\n\x1B\x08\t -=[]\\\\;'`,./\
    \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\x15\x04\x05\x16\x14\x13\x12\x11\0/*-+\n1234567890.\\";
const FIRST_SHIFTED: u8 = 0x1E;
const SHIFTED: &[u8; 27] = b"!@#$%^&*()\0\0\0\0\0_+{}||:\"~<>?";

/// The keys that games and the desktop follow while they are held, with the codes that a PS/2 keyboard sends.
const FOLLOWED: [(u8, u16); 10] = [
    (0x2B, 0x0F),
    (0x3D, 0x3E),
    (0x4F, 0x4D),
    (0x50, 0x4B),
    (0x51, 0x50),
    (0x52, 0x48),
    (0x1E, 0x02),
    (0x1F, 0x03),
    (0x20, 0x04),
    (0x21, 0x05),
];
const FOLLOWED_MODIFIERS: [(u8, u16); 4] = [(CONTROL, 0x1D), (SHIFT, 0x2A), (ALT, 0x38), (SYSTEM, 0x5B)];

fn character(usage: u8, modifiers: u8) -> Option<u8> {
    let plain = *PLAIN.get(usize::from(usage)).filter(|&&character| character != 0)?;
    let is_shifted = modifiers & SHIFT != 0;
    let special = usage.checked_sub(FIRST_SHIFTED).and_then(|index| SHIFTED.get(usize::from(index)));
    let character = match special {
        Some(&special) if is_shifted && special != 0 => special,
        _ if is_shifted => plain.to_ascii_uppercase(),
        _ => plain,
    };
    Some(if modifiers & CONTROL != 0 { key::with_control(character) } else { character })
}

fn code(usage: u8) -> Option<u16> {
    FOLLOWED.iter().find(|followed| followed.0 == usage).map(|followed| followed.1)
}

#[derive(Default)]
struct Keys {
    pressed: [u8; 6],
    modifiers: u8,
}

fn keys(pressed: [u8; 6]) -> impl Iterator<Item = u8> {
    pressed.into_iter().filter(|&usage| usage != 0 && usage != TOO_MANY_KEYS)
}

impl Keys {
    fn change(&mut self, report: [u8; 8], mut event: impl FnMut(u16), mut typed: impl FnMut(u8, u8)) {
        let [modifiers, _, pressed @ ..] = report;
        for (mask, code) in FOLLOWED_MODIFIERS {
            match (self.modifiers & mask != 0, modifiers & mask != 0) {
                (false, true) => event(code),
                (true, false) => event(code | RELEASED),
                _ => {}
            }
        }
        for usage in keys(pressed).filter(|usage| !self.pressed.contains(usage)) {
            code(usage).into_iter().for_each(&mut event);
            if let Some(character) = character(usage, modifiers) {
                typed(usage, character);
            }
        }
        for code in keys(self.pressed).filter(|usage| !pressed.contains(usage)).filter_map(code) {
            event(code | RELEASED);
        }
        *self = Self { pressed, modifiers };
    }
}

struct Keyboard {
    reports: Reports,
    keys: Keys,
}

static KEYBOARD: TaskLock<Option<Keyboard>> = TaskLock::new(None);

fn open(found: &Found) -> Option<Keyboard> {
    let interface = found.interface(|class| class == BOOT_KEYBOARD)?;
    let endpoint = interface.endpoint(Transfer::Interrupt, true)?;
    let mut host = UHCI.host.lock();
    let host = host.as_mut()?;
    found.configure(host)?;
    let use_boot_reports = request::set_protocol(interface.number, request::BOOT_PROTOCOL);
    if host.control(found.target, &use_boot_reports, Data::None).is_none() {
        log!("[usb-kbd] SET_PROTOCOL(boot) failed");
        return None;
    }
    host.control(found.target, &request::report_only_changes(interface.number), Data::None);
    let [class, subclass, protocol] = interface.class;
    log!(
        "[usb-kbd] enumerated HID boot keyboard: class={class:02x} subclass={subclass:02x} proto={protocol:02x}  \
         interrupt-in=ep{}(maxp={})  SET_PROTOCOL(boot)=ok",
        endpoint.number,
        endpoint.max_packet
    );
    Some(Keyboard { reports: host.reports(found.target, endpoint)?, keys: Keys::default() })
}

fn poll(mut typed: impl FnMut(u8, u8)) {
    let mut keyboard = KEYBOARD.lock();
    let Some(Keyboard { reports, keys }) = keyboard.as_mut() else { return };
    if let Some((report, _)) = reports.next().filter(|&(_, len)| len >= SHORTEST) {
        keys.change(report, input::push_event, |usage, character| {
            input::push(character);
            typed(usage, character);
        });
    }
}

fn self_test() {
    const POLLS: usize = 200;
    if KEYBOARD.lock().is_none() {
        return log!("[usb-kbd] no USB HID boot keyboard found (none attached; PS/2 keyboard + USB tablet intact).\n");
    }
    let mut count = 0;
    for _ in 0..POLLS {
        poll(|usage, character| {
            count += 1;
            log!("[usb-kbd] decoded key: usage={usage:02x} -> '{}'", character.escape_ascii());
        });
        sleep_ms(10);
    }
    log!("[ ok ] usb-kbd up: HID boot keyboard on UHCI, {POLLS} poll(s), {count} key(s) decoded\n");
}

export! {
    fn usb_kbd_init() -> c_int {
        let keyboard = first_device(open);
        let result = if keyboard.is_some() { 0 } else { -1 };
        *KEYBOARD.lock() = keyboard;
        result
    }
    fn usb_kbd_poll() { poll(|_, _| {}) }
    fn usb_kbd_selftest() { self_test() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testkit::{Fold, Recording, Rng};

    #[test]
    fn reports_give_the_events_and_characters_of_the_c() {
        let mut recording = Recording::open("usb_keys");
        let mut rng = Rng::new(38);
        let mut keys = Keys::default();
        for round in 0..20 {
            let mut fold = Fold::default();
            for _ in 0..1000 {
                let mut report = [0; 8];
                report[0] = if rng.below(3) == 0 { rng.byte() } else { 0 };
                for place in &mut report[2..] {
                    *place = match rng.below(4) {
                        0 => rng.below(0x70) as u8,
                        1 => rng.pick(&[0x2B, 0x4F, 0x50, 0x51, 0x52, 0x1E, 0x1F]),
                        _ => 0,
                    };
                }
                let (mut events, mut characters) = (Vec::new(), Vec::new());
                keys.change(report, |event| events.push(event), |_, character| characters.push(character));
                events.into_iter().for_each(|event| fold.number(event));
                fold.number(-1);
                fold.bytes(&characters);
            }
            recording.check_fold(&format!("round {round}"), &mut fold);
        }
        recording.finish();
    }
}
