pub type Setup = [u8; 8];

pub const DEVICE: u8 = 1;
pub const CONFIGURATION: u8 = 2;
pub const BOOT_PROTOCOL: u8 = 0;
pub const OWN_PROTOCOL: u8 = 1;

const FROM_DEVICE: u8 = 0x80;
const FROM_INTERFACE: u8 = 0x81;
const TO_INTERFACE: u8 = 0x21;
const TO_ENDPOINT: u8 = 0x02;

pub fn get_descriptor(kind: u8, len: u16) -> Setup {
    let [low, high] = len.to_le_bytes();
    [FROM_DEVICE, 0x06, 0, kind, 0, 0, low, high]
}

pub fn get_string(index: u8, len: u8) -> Setup {
    const TEXT: u8 = 3;
    const ENGLISH: [u8; 2] = [0x09, 0x04];
    [FROM_DEVICE, 0x06, index, TEXT, ENGLISH[0], ENGLISH[1], len, 0]
}

pub fn get_report_layout(interface: u8, len: u16) -> Setup {
    const REPORT_LAYOUT: u8 = 0x22;
    let [low, high] = len.to_le_bytes();
    [FROM_INTERFACE, 0x06, 0, REPORT_LAYOUT, interface, 0, low, high]
}

pub fn set_address(address: u8) -> Setup {
    [0, 0x05, address, 0, 0, 0, 0, 0]
}

pub fn set_configuration(value: u8) -> Setup {
    [0, 0x09, value, 0, 0, 0, 0, 0]
}

pub fn set_interface(interface: u8, alternative: u8) -> Setup {
    const SET_INTERFACE: u8 = 0x0B;
    [0x01, SET_INTERFACE, alternative, 0, interface, 0, 0, 0]
}

pub fn set_protocol(interface: u8, protocol: u8) -> Setup {
    [TO_INTERFACE, 0x0B, protocol, 0, interface, 0, 0, 0]
}

pub fn report_only_changes(interface: u8) -> Setup {
    [TO_INTERFACE, 0x0A, 0, 0, interface, 0, 0, 0]
}

pub fn reset_mass_storage(interface: u8) -> Setup {
    [TO_INTERFACE, 0xFF, 0, 0, interface, 0, 0, 0]
}

pub fn clear_halt(endpoint: u8) -> Setup {
    [TO_ENDPOINT, 0x01, 0, 0, endpoint, 0, 0, 0]
}
