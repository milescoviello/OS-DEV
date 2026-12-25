pub type Setup = [u8; 8];

pub const DEVICE: u8 = 1;
pub const CONFIGURATION: u8 = 2;
pub const BOOT_PROTOCOL: u8 = 0;

const FROM_DEVICE: u8 = 0x80;
const TO_INTERFACE: u8 = 0x21;
const TO_ENDPOINT: u8 = 0x02;

pub fn get_descriptor(kind: u8, len: u8) -> Setup {
    [FROM_DEVICE, 0x06, 0, kind, 0, 0, len, 0]
}

pub fn set_address(address: u8) -> Setup {
    [0, 0x05, address, 0, 0, 0, 0, 0]
}

pub fn set_configuration(value: u8) -> Setup {
    [0, 0x09, value, 0, 0, 0, 0, 0]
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
