use core::mem::take;

/// The three numbers of a touchpad of ALPS with the third version of their protocol, of the kind that Linux calls
/// Rushmore. The last number is that of its firmware.
const MODEL: [u8; 3] = [0x73, 0x03, 0x0A];
const FAMILY: [u8; 2] = [0x88, 0x08];

const POLL: u8 = 0xF0;
const USE_DEFAULTS: u8 = 0xF6;
const SCALE_1_TO_1: u8 = 0xE6;
const SCALE_2_TO_1: u8 = 0xE7;
const SET_RATE: u8 = 0xF3;
const IDENTIFY: u8 = 0xF2;
const SET_RESOLUTION: u8 = 0xE8;
const END_ECHO: u8 = 0xEC;
const STREAM: u8 = 0xEA;

const FIRST_BITS: u8 = 0x8F;
const PACKET: usize = 6;

pub trait Wire {
    fn tell(&mut self, bytes: &[u8]);
    fn state(&mut self) -> [u8; 3];
    fn identify(&mut self);
}

/// A half of a byte goes to the touchpad as a command of a mouse with a value that the command takes.
const fn as_command(half: u8) -> (u8, Option<u8>) {
    match half & 15 {
        0 => (POLL, None),
        1 => (USE_DEFAULTS, None),
        2 => (SCALE_2_TO_1, None),
        3 => (SET_RATE, Some(10)),
        4 => (SET_RATE, Some(20)),
        5 => (SET_RATE, Some(40)),
        6 => (SET_RATE, Some(60)),
        7 => (SET_RATE, Some(80)),
        8 => (SET_RATE, Some(100)),
        9 => (SET_RATE, Some(200)),
        10 => (IDENTIFY, None),
        15 => (SCALE_1_TO_1, None),
        half => (SET_RESOLUTION, Some(half - 11)),
    }
}

struct Registers<'a, W>(&'a mut W);

impl<W: Wire> Registers<'_, W> {
    fn send(&mut self, half: u8) {
        match as_command(half) {
            (command, Some(value)) => self.0.tell(&[command, value]),
            (IDENTIFY, None) => self.0.identify(),
            (command, None) => self.0.tell(&[command]),
        }
    }

    fn go_to(&mut self, register: u16) {
        self.0.tell(&[END_ECHO]);
        for shift in [12, 8, 4, 0] {
            self.send((register >> shift) as u8);
        }
    }

    fn read(&mut self, register: u16) -> Option<u8> {
        self.go_to(register);
        let [high, low, value] = self.0.state();
        (u16::from_be_bytes([high, low]) == register).then_some(value)
    }

    fn write_here(&mut self, value: u8) {
        self.send(value >> 4);
        self.send(value);
    }

    fn write(&mut self, register: u16, value: u8) {
        self.go_to(register);
        self.write_here(value);
    }

    fn report_places(&mut self) -> Option<()> {
        const MODE: u16 = 0xC2C4;
        const IS_ABSOLUTE: u8 = 1 << 1;
        // The maker has not said what these are for. Linux sets them like this, too.
        self.read(0xC2D9)?;
        self.write(0xC2CB, 0);
        let before = self.read(0xC2C6)?;
        self.write_here(before & !(1 << 1));
        self.write(0xC2C9, 100);
        let mode = self.read(MODE)?;
        self.write_here(mode | IS_ABSOLUTE);
        (self.read(MODE)? & IS_ABSOLUTE != 0).then_some(())
    }
}

pub fn start(wire: &mut impl Wire, model: [u8; 3], firmware: [u8; 3]) -> bool {
    if model != MODEL || firmware[..2] != FAMILY {
        return false;
    }
    wire.tell(&[END_ECHO, END_ECHO, END_ECHO]);
    let is_listening = wire.state()[..2] == FAMILY;
    let is_done = is_listening && Registers(wire).report_places().is_some();
    wire.tell(&[STREAM]);
    is_done
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Touch {
    x: i32,
    y: i32,
    pressure: u8,
    fingers: u8,
    buttons: i32,
}

#[derive(Default)]
pub struct Packets {
    bytes: [u8; PACKET],
    received: usize,
    position: Option<Touch>,
    lost: u32,
}

impl Packets {
    /// A touchpad that lost its power for a moment is a mouse again.
    pub fn are_of_a_mouse(&self) -> bool {
        const SOME_PACKETS: u32 = 60;
        self.lost >= SOME_PACKETS
    }

    pub fn receive(&mut self, byte: u8) -> Option<Touch> {
        let is_first = byte & FIRST_BITS == FIRST_BITS;
        if is_first || self.received != 0 && byte & 0x80 != 0 {
            self.received = 0;
        }
        if self.received == 0 && !is_first {
            self.lost += 1;
            return None;
        }
        self.bytes[self.received] = byte;
        self.received += 1;
        if self.received < PACKET {
            return None;
        }
        (self.received, self.lost) = (0, 0);
        let [a, b, c, d, e, f] = self.bytes.map(i32::from);
        if f & 0x40 != 0 {
            let fingers = (f & 3).max(f >> 2 & 3) as u8 + 1;
            return self.position.take().map(|touch| Touch { fingers, ..touch });
        }
        if a & 0x40 != 0 && f == 0x3F {
            return None;
        }
        let touch = Touch {
            x: b << 4 | e >> 2 & 0xC | a >> 4 & 3,
            y: c << 4 | e & 0xF,
            pressure: f as u8,
            fingers: 1,
            buttons: d & 7 | d >> 4 & 7,
        };
        let has_more = e & 0x40 != 0;
        self.position = has_more.then_some(touch);
        (!has_more).then_some(touch)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub right: i32,
    pub down: i32,
    pub turned_up: i32,
    pub buttons: i32,
}

#[derive(Default)]
pub struct Hand {
    is_down: bool,
    place: Option<(i32, i32)>,
    fingers: u8,
    most_fingers: u8,
    since_ms: u64,
    travelled: i32,
    rest: (i32, i32),
    scrolled: i32,
    is_dragging: bool,
    tapped: i32,
    tap_ends_ms: u64,
    last_tap_ms: u64,
}

const LEFT: i32 = 1;
const RIGHT: i32 = 2;
const MIDDLE: i32 = 4;

/// The lengths are in the units of the touchpad, about 20 for a millimetre.
impl Hand {
    fn put_down(&mut self, now_ms: u64) {
        const SECOND_TAP_MS: u64 = 300;
        self.is_dragging = self.last_tap_ms != 0 && now_ms - self.last_tap_ms < SECOND_TAP_MS;
        (self.is_down, self.place, self.since_ms) = (true, None, now_ms);
        (self.most_fingers, self.travelled, self.scrolled, self.rest) = (0, 0, 0, (0, 0));
        self.tapped = 0;
    }

    fn lift(&mut self, now_ms: u64) {
        const LONGEST_TAP_MS: u64 = 200;
        const LONGEST_WAY: i32 = 40;
        const CLICK_MS: u64 = 60;
        self.is_down = false;
        self.last_tap_ms = 0;
        let is_tap = now_ms - self.since_ms < LONGEST_TAP_MS && self.travelled < LONGEST_WAY;
        if is_tap && !take(&mut self.is_dragging) {
            self.tapped = match self.most_fingers {
                0 | 1 => LEFT,
                2 => RIGHT,
                _ => MIDDLE,
            };
            self.tap_ends_ms = now_ms + CLICK_MS;
            self.last_tap_ms = if self.tapped == LEFT { now_ms } else { 0 };
        }
        self.is_dragging = false;
    }

    /// Slow fingers aim and fast ones cross the screen.
    fn pointer(&mut self, right: i32, down: i32) -> (i32, i32) {
        const STILL: i32 = 8;
        const ONE: i32 = 256;
        const SLOWEST: i32 = 110;
        const FASTEST: i32 = 420;
        if self.travelled < STILL {
            return (0, 0);
        }
        let gain = (SLOWEST + (right.abs() + down.abs()) * 6).min(FASTEST);
        let whole = (self.rest.0 + right * gain, self.rest.1 + down * gain);
        self.rest = (whole.0 % ONE, whole.1 % ONE);
        (whole.0 / ONE, whole.1 / ONE)
    }

    fn scroll(&mut self, down: i32) -> i32 {
        const ONE_TURN: i32 = 70;
        self.scrolled += down;
        let turns = self.scrolled / ONE_TURN;
        self.scrolled %= ONE_TURN;
        -turns
    }

    pub fn feel(&mut self, touch: &Touch, now_ms: u64) -> Action {
        const LIGHTEST_TOUCH: u8 = 30;
        const LIGHTEST_HOLD: u8 = 20;
        let is_down = touch.pressure >= if self.is_down { LIGHTEST_HOLD } else { LIGHTEST_TOUCH };
        match (self.is_down, is_down) {
            (false, true) => self.put_down(now_ms),
            (true, false) => self.lift(now_ms),
            _ => {}
        }
        let mut action = Action { buttons: touch.buttons, ..Action::default() };
        if self.is_down {
            if self.fingers != touch.fingers {
                self.place = None;
            }
            self.fingers = touch.fingers;
            self.most_fingers = self.most_fingers.max(touch.fingers);
            let before = self.place.replace((touch.x, touch.y)).unwrap_or((touch.x, touch.y));
            let (right, down) = (touch.x - before.0, touch.y - before.1);
            self.travelled = self.travelled.saturating_add(right.abs() + down.abs());
            if touch.fingers > 1 {
                action.turned_up = self.scroll(down);
            } else {
                (action.right, action.down) = self.pointer(right, down);
            }
        }
        action.buttons |= self.held(now_ms);
        action
    }

    /// Nothing comes from the touchpad when the hand is gone, so the end of a tap has to be asked for.
    pub fn is_tap_over(&mut self, now_ms: u64) -> bool {
        self.tapped != 0 && now_ms >= self.tap_ends_ms && take(&mut self.tapped) != 0
    }

    fn held(&self, now_ms: u64) -> i32 {
        let of_tap = if now_ms < self.tap_ends_ms { self.tapped } else { 0 };
        of_tap | if self.is_dragging { LEFT } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A touchpad whose registers are written and read through commands of a mouse.
    #[derive(Default)]
    struct Pad {
        registers: std::collections::BTreeMap<u16, u8>,
        said: Vec<u8>,
        address: u16,
        halves: Vec<u8>,
        listens: bool,
    }

    impl Pad {
        fn take(&mut self, half: u8) {
            self.halves.push(half);
            match self.halves[..] {
                [a, b, c, d] if self.address == 0 => {
                    self.address = [a, b, c, d].iter().fold(0, |all, &half| all << 4 | u16::from(half));
                    self.halves.clear();
                }
                [high, low] if self.address != 0 => {
                    self.registers.insert(self.address, high << 4 | low);
                    self.halves.clear();
                }
                _ => {}
            }
        }
    }

    impl Wire for Pad {
        fn tell(&mut self, bytes: &[u8]) {
            self.said.extend(bytes);
            if self.listens && bytes == [END_ECHO] {
                (self.address, self.halves) = (0, Vec::new());
            } else if self.listens {
                let half = (0..16).find(|&half| {
                    let (command, value) = as_command(half);
                    [command].into_iter().chain(value).eq(bytes.iter().copied())
                });
                half.into_iter().for_each(|half| self.take(half));
            }
        }

        fn identify(&mut self) {
            self.tell(&[IDENTIFY]);
        }

        fn state(&mut self) -> [u8; 3] {
            if !self.listens {
                self.listens = self.said.ends_with(&[END_ECHO; 3]);
                return [0x88, 0x08, 0x22];
            }
            let [high, low] = self.address.to_be_bytes();
            [high, low, self.registers.get(&self.address).copied().unwrap_or(0x03)]
        }
    }

    #[test]
    fn a_known_touchpad_is_told_to_report_places() {
        let mut pad = Pad::default();
        assert!(start(&mut pad, [0x73, 0x03, 0x0A], [0x88, 0x08, 0x22]));
        assert_eq!(pad.registers[&0xC2C4], 0x03);
        assert_eq!((pad.registers[&0xC2C6], pad.registers[&0xC2C9]), (0x01, 100));
        assert_eq!(pad.said.last(), Some(&STREAM));
        let mut other = Pad::default();
        assert!(!start(&mut other, [0x73, 0x03, 0x0A], [0x88, 0xB1, 0x22]) && other.said.is_empty());
    }

    fn packet(x: i32, y: i32, pressure: u8, buttons: u8, has_more: bool) -> [u8; 6] {
        [
            0x8F | (x << 4 & 0x30) as u8,
            (x >> 4 & 0x7F) as u8,
            (y >> 4 & 0x7F) as u8,
            0x08 | buttons,
            (y & 0xF) as u8 | (x << 2 & 0x30) as u8 | if has_more { 0x40 } else { 0 },
            pressure,
        ]
    }

    fn receive(packets: &mut Packets, bytes: &[u8]) -> Vec<Touch> {
        bytes.iter().filter_map(|&byte| packets.receive(byte)).collect()
    }

    #[test]
    fn packets_say_where_the_fingers_are() {
        let mut packets = Packets::default();
        let touch = Touch { x: 1234, y: 777, pressure: 60, fingers: 1, buttons: 1 };
        assert_eq!(receive(&mut packets, &packet(1234, 777, 60, 1, false)), [touch]);
        assert_eq!(receive(&mut packets, &packet(1234, 777, 60, 1, true)), []);
        assert_eq!(receive(&mut packets, &[0xCF, 0x10, 0x10, 0x0F, 0, 0x41]), [Touch { fingers: 2, ..touch }]);
        assert_eq!(receive(&mut packets, &[0x12, 0x8F, 0x01]), []);
        assert_eq!(
            receive(&mut packets, &packet(5, 6, 0, 0, false)),
            [Touch { x: 5, y: 6, fingers: 1, ..Touch::default() }]
        );
    }

    fn touch(x: i32, y: i32, fingers: u8) -> Touch {
        Touch { x, y, pressure: 60, fingers, buttons: 0 }
    }

    #[test]
    fn one_finger_points_and_two_scroll() {
        let mut hand = Hand::default();
        assert_eq!(hand.feel(&touch(500, 500, 1), 1000), Action::default());
        let ways = (1..=20).map(|step| hand.feel(&touch(500 + step * 10, 500, 1), 1000 + step as u64 * 10));
        let right: i32 = ways.map(|action| action.right).sum();
        assert!((100..200).contains(&right), "{right}");
        let turns: i32 =
            (0..30).map(|step| hand.feel(&touch(700, 500 + step * 10, 2), 1300)).map(|a| a.turned_up).sum();
        assert_eq!(turns, -4);
        assert_eq!(hand.feel(&Touch::default(), 2000), Action::default());
    }

    #[test]
    fn short_touches_are_clicks_and_the_second_one_drags() {
        let mut hand = Hand::default();
        hand.feel(&touch(500, 500, 1), 1000);
        assert_eq!(hand.feel(&Touch::default(), 1080).buttons, LEFT);
        assert!(!hand.is_tap_over(1100) && hand.is_tap_over(1140) && !hand.is_tap_over(1200));
        assert_eq!(hand.feel(&touch(500, 500, 1), 1200).buttons, LEFT);
        assert_eq!(hand.feel(&touch(560, 500, 1), 1500).buttons, LEFT);
        assert_eq!(hand.feel(&Touch::default(), 1600).buttons, 0);
        hand.feel(&touch(500, 500, 2), 3000);
        assert_eq!(hand.feel(&Touch::default(), 3080).buttons, RIGHT);
        hand.feel(&touch(500, 500, 1), 5000);
        assert_eq!(hand.feel(&Touch::default(), 5500).buttons, 0);
    }
}
