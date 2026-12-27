use crate::request::Setup;

pub const CLASS: u8 = 0x09;

const DESCRIPTOR: u8 = 0x29;
const DESCRIPTOR_WITH_USB_3: u8 = 0x2A;
pub const DESCRIPTOR_LEN: usize = 12;

const FROM_HUB: u8 = 0xA0;
const TO_HUB: u8 = 0x20;
const FROM_PORT: u8 = 0xA3;
const TO_PORT: u8 = 0x23;

const GET_STATUS: u8 = 0x00;
const CLEAR: u8 = 0x01;
const SET: u8 = 0x03;
const GET_DESCRIPTOR: u8 = 0x06;
const SET_DEPTH: u8 = 0x0C;

pub const RESET: u8 = 4;
pub const POWER: u8 = 8;
/// What changed at a port stays marked until it is cleared, one kind at a time.
pub const CHANGES: [u8; 5] = [16, 17, 18, 19, 20];
pub const RESET_CHANGED: u32 = 1 << 20;
const CHANGES_WITH_USB_3: [u8; 2] = [25, 29];

pub fn get_descriptor(has_usb_3: bool) -> Setup {
    let kind = if has_usb_3 { DESCRIPTOR_WITH_USB_3 } else { DESCRIPTOR };
    [FROM_HUB, GET_DESCRIPTOR, 0, kind, 0, 0, DESCRIPTOR_LEN as u8, 0]
}

pub fn set_depth(depth: u8) -> Setup {
    [TO_HUB, SET_DEPTH, depth, 0, 0, 0, 0, 0]
}

pub fn get_port_status(port: u8) -> Setup {
    [FROM_PORT, GET_STATUS, 0, 0, port, 0, 4, 0]
}

pub fn set_port(port: u8, feature: u8) -> Setup {
    [TO_PORT, SET, feature, 0, port, 0, 0, 0]
}

pub fn clear_port(port: u8, feature: u8) -> Setup {
    [TO_PORT, CLEAR, feature, 0, port, 0, 0, 0]
}

pub fn changes(has_usb_3: bool) -> impl Iterator<Item = u8> {
    CHANGES.into_iter().chain(CHANGES_WITH_USB_3.into_iter().filter(move |_| has_usb_3))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hub {
    pub ports: u8,
    pub power_ms: u64,
    pub think_time: u8,
}

impl Hub {
    pub fn new(descriptor: &[u8; DESCRIPTOR_LEN]) -> Option<Self> {
        let [_, _, ports, features, _, power, ..] = *descriptor;
        let think_time = features >> 5 & 3;
        (ports != 0).then_some(Self { ports, power_ms: u64::from(power) * 2, think_time })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    Full = 1,
    Low = 2,
    High = 3,
    Super = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortStatus(pub u32);

impl PortStatus {
    pub const fn is_connected(self) -> bool {
        self.0 & 1 != 0
    }

    pub const fn is_enabled(self) -> bool {
        self.0 & 2 != 0
    }

    pub const fn has_connection_changed(self) -> bool {
        self.0 & 1 << 16 != 0
    }

    pub const fn speed(self, has_usb_3: bool) -> Speed {
        match (has_usb_3, self.0 >> 9 & 3) {
            (true, _) => Speed::Super,
            (false, 0) => Speed::Full,
            (false, 1) => Speed::Low,
            (false, _) => Speed::High,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hub_says_what_its_ports_need() {
        let hub = Hub::new(&[9, 0x29, 4, 0xE9, 0, 50, 100, 0, 0xFF, 0, 0, 0]);
        assert_eq!(hub, Some(Hub { ports: 4, power_ms: 100, think_time: 3 }));
        assert_eq!(Hub::new(&[0; DESCRIPTOR_LEN]), None);
    }

    #[test]
    fn the_status_of_a_port_has_the_speed_of_its_device() {
        let status = PortStatus(0x0001_0303);
        assert!(status.is_connected() && status.is_enabled() && status.has_connection_changed());
        assert_eq!(status.speed(false), Speed::Low);
        assert_eq!(PortStatus(0x0503).speed(false), Speed::High);
        assert_eq!(PortStatus(0x0103).speed(false), Speed::Full);
        assert_eq!(PortStatus(0x0203).speed(true), Speed::Super);
    }
}
