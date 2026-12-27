use alloc::vec::Vec;

use super::{Setup, descriptors, push};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Number,
    Switch,
    Choice(&'static [(i32, &'static str)]),
}

/// The numbers for programs are those of Linux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    pub number: u32,
    pub name: &'static str,
    pub kind: Kind,
    is_of_lens: bool,
    bit: u8,
    selector: u8,
    pub bytes: u8,
    is_signed: bool,
}

const fn picture(number: u32, name: &'static str, bit: u8, selector: u8) -> Control {
    let kind = Kind::Number;
    Control { number, name, kind, is_of_lens: false, bit, selector, bytes: 2, is_signed: false }
}

const MAINS: Kind = Kind::Choice(&[(0, "Disabled"), (1, "50 Hz"), (2, "60 Hz")]);
const EXPOSURE: Kind = Kind::Choice(&[(1, "Manual Mode"), (3, "Aperture Priority Mode")]);

const ALL: [Control; 14] = [
    Control { is_signed: true, ..picture(0x0098_0900, "Brightness", 0, 2) },
    picture(0x0098_0901, "Contrast", 1, 3),
    picture(0x0098_0902, "Saturation", 3, 7),
    Control { is_signed: true, ..picture(0x0098_0903, "Hue", 2, 6) },
    Control { kind: Kind::Switch, bytes: 1, ..picture(0x0098_090C, "White Balance, Automatic", 12, 0x0B) },
    picture(0x0098_0910, "Gamma", 5, 9),
    picture(0x0098_0913, "Gain", 9, 4),
    Control { kind: MAINS, bytes: 1, ..picture(0x0098_0918, "Power Line Frequency", 10, 5) },
    picture(0x0098_091A, "White Balance Temperature", 6, 0x0A),
    picture(0x0098_091B, "Sharpness", 4, 8),
    picture(0x0098_091C, "Backlight Compensation", 8, 1),
    Control { kind: EXPOSURE, bytes: 1, is_of_lens: true, ..picture(0x009A_0901, "Auto Exposure", 1, 2) },
    Control { bytes: 4, is_of_lens: true, ..picture(0x009A_0902, "Exposure Time, Absolute", 3, 4) },
    Control {
        kind: Kind::Switch,
        bytes: 1,
        is_of_lens: true,
        ..picture(EXPOSURE_FIRST, "Exposure, Dynamic Framerate", 2, 3)
    },
];
const EXPOSURE_FIRST: u32 = 0x009A_0903;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Now = 0x81,
    Lowest = 0x82,
    Highest = 0x83,
    Step = 0x84,
    Usual = 0x87,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Controls {
    interface: u8,
    lens: u8,
    processor: u8,
    pub all: Vec<Control>,
}

impl Controls {
    pub fn read(configuration: &[u8]) -> Option<Self> {
        const INTERFACE: u8 = 4;
        const VIDEO: u8 = 0x24;
        const INPUT: u8 = 2;
        const CAMERA: [u8; 2] = 0x0201_u16.to_le_bytes();
        const PROCESSOR: u8 = 5;
        let mut own = Self::default();
        let mut is_control = false;
        for bytes in descriptors(configuration) {
            match (bytes[1], bytes.get(2).copied()?) {
                (INTERFACE, number) => {
                    is_control = bytes.get(5..7) == Some(&[super::CLASS, super::CONTROL]);
                    if is_control {
                        own.interface = number;
                    }
                }
                (VIDEO, INPUT) if is_control && bytes.get(4..6) == Some(&CAMERA) => {
                    own.lens = bytes[3];
                    own.add(true, bytes.get(15..)?)?;
                }
                (VIDEO, PROCESSOR) if is_control => {
                    own.processor = *bytes.get(3)?;
                    own.add(false, bytes.get(8..)?)?;
                }
                _ => {}
            }
        }
        own.all.sort_unstable_by_key(|control| control.number);
        Some(own)
    }

    fn add(&mut self, is_of_lens: bool, bits: &[u8]) -> Option<()> {
        let has = |bit: u8| bits.get(usize::from(bit / 8)).is_some_and(|byte| byte >> (bit % 8) & 1 != 0);
        for control in ALL.iter().filter(|control| control.is_of_lens == is_of_lens && has(control.bit)) {
            push(&mut self.all, *control)?;
        }
        Some(())
    }

    fn request(&self, control: &Control, kind: u8, request: u8) -> Setup {
        let unit = if control.is_of_lens { self.lens } else { self.processor };
        [kind, request, 0, control.selector, self.interface, unit, control.bytes, 0]
    }

    pub fn ask(&self, control: &Control, what: Ask) -> Setup {
        self.request(control, super::FROM_CAMERA, what as u8)
    }

    pub fn set(&self, control: &Control) -> Setup {
        self.request(control, super::TO_CAMERA, super::SET)
    }
}

/// Linux counts the ways to choose the exposure, where a camera has a bit for each.
const EXPOSURE_BITS: [(i32, u8); 2] = [(1, 1), (3, 8)];

impl Control {
    fn is_exposure(&self) -> bool {
        self.kind == EXPOSURE
    }

    pub fn value(&self, bytes: &[u8; 4]) -> i32 {
        let value = match (self.bytes, self.is_signed) {
            (1, _) => bytes[0].into(),
            (2, true) => i16::from_le_bytes([bytes[0], bytes[1]]).into(),
            (2, false) => u16::from_le_bytes([bytes[0], bytes[1]]).into(),
            _ => i32::from_le_bytes(*bytes),
        };
        if self.is_exposure() {
            return EXPOSURE_BITS.iter().find(|(_, bit)| i32::from(*bit) == value).map_or(1, |(own, _)| *own);
        }
        value
    }

    pub fn to_bytes(self, value: i32) -> [u8; 4] {
        if self.is_exposure() {
            return EXPOSURE_BITS
                .iter()
                .find(|(own, _)| *own == value)
                .map_or([1, 0, 0, 0], |(_, bit)| [*bit, 0, 0, 0]);
        }
        value.to_le_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: &[u8] = include_bytes!("../../../../tests/usb/laptop-camera.bin");

    #[test]
    fn the_camera_of_a_laptop_has_these_controls() {
        let controls = Controls::read(LAPTOP).unwrap();
        let names: Vec<_> = controls.all.iter().map(|control| control.name).collect();
        assert_eq!(names.len(), 12);
        assert!(names.contains(&"Brightness") && names.contains(&"Exposure Time, Absolute"));
        assert!(!names.contains(&"Backlight Compensation") || names.contains(&"Gamma"));
        assert!(controls.all.is_sorted_by_key(|control| control.number));
        let brightness = &controls.all[0];
        assert_eq!(controls.ask(brightness, Ask::Highest), [0xA1, 0x83, 0, 2, 0, 2, 2, 0]);
        assert_eq!(controls.set(controls.all.last().unwrap()), [0x21, 1, 0, 4, 0, 1, 4, 0]);
    }

    #[test]
    fn values_have_the_size_and_the_sign_of_the_camera() {
        let [brightness, contrast] = [ALL[0], ALL[1]];
        assert_eq!((brightness.value(&[0xF0, 0xFF, 0, 0]), contrast.value(&[0xF0, 0xFF, 0, 0])), (-16, 0xFFF0));
        assert_eq!(brightness.to_bytes(-16)[..2], [0xF0, 0xFF]);
        let exposure = ALL[11];
        assert_eq!([1, 8].map(|bit| exposure.value(&[bit, 0, 0, 0])), [1, 3]);
        assert_eq!([1, 3].map(|own| exposure.to_bytes(own)[0]), [1, 8]);
    }
}
