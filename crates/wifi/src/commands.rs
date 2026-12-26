use alloc::vec::Vec;

use crate::bytes::Bytes;
use crate::channels::Channel;
use crate::firmware::{Firmware, Image};

pub const RADIO_CONTEXT: u16 = 0x08;
pub const STATION: u16 = 0x18;
pub const QUEUE: u16 = 0x1D;
pub const SCAN: u16 = 0x51;
pub const RADIO: u16 = 0x6A;
pub const RADIO_DATA: u16 = 0x6C;
pub const POWER: u16 = 0x77;
pub const HEAT: u16 = 0x7E;
pub const STORAGE: u16 = 0x88;
pub const SENDERS: u16 = 0x98;
pub const BLUETOOTH: u16 = 0x9B;
pub const GATHERING: u16 = 0xD1;
pub const BEACON_FILTER: u16 = 0xD2;
pub const COMMAND_QUEUE: u16 = 0x500;

pub const HELPER_STATION: u8 = 1;
pub const HELPER_QUEUE: u8 = 1;
const HELPER_CONTEXT: u32 = 4;
const ALL_TRAFFIC: u8 = 8;
const ADD: u32 = 1;

pub fn senders(firmware: &Firmware) -> Vec<u8> {
    Bytes::default().u32(firmware.senders()).0
}

pub fn radio(firmware: &Firmware, image: Image) -> Vec<u8> {
    let calibration = firmware.calibration(image);
    Bytes::default().u32(firmware.radio).u32(calibration.flow).u32(calibration.event).0
}

/// Bluetooth and Wi-Fi share the antennas. This gives them to Wi-Fi.
pub fn bluetooth() -> Vec<u8> {
    const WIFI: u32 = 3;
    const RETRIES_AT_5_GHZ: u32 = 1 << 4;
    Bytes::default().u32(WIFI).u32(RETRIES_AT_5_GHZ).0
}

/// How long the card gathers frames before it wakes the machine.
pub fn gathering() -> Vec<u8> {
    const OFF: u32 = 3;
    const KINDS: usize = 5;
    const LONG_US: u32 = 1_000_000;
    const OLDEST_US: u32 = 400;
    const IDLE_US: u32 = 160;
    let start = Bytes::default().u32(OFF).u32(4096).u32(8192);
    let long = (0..KINDS * 2).fold(start, |bytes, _| bytes.u32(LONG_US));
    (0..KINDS).fold(long, |bytes, _| bytes.u32(OLDEST_US).u32(IDLE_US)).0
}

pub fn read_storage(section: u16) -> Vec<u8> {
    const LONGEST: u16 = 2048;
    Bytes::default().zeros(2).u16(section).u16(0).u16(LONGEST).0
}

pub fn read_answer(answer: &[u8]) -> Option<&[u8]> {
    const HEAD: usize = 8;
    let [_, _, len_low, len_high, _, _, 0, 0] = *answer.first_chunk::<HEAD>()? else { return None };
    answer.get(HEAD..HEAD + usize::from(u16::from_le_bytes([len_low, len_high])))
}

pub fn queue(queue: u8, station: u8, channel: u8) -> Vec<u8> {
    const WINDOW: u8 = 64;
    const IS_ON: u8 = 1;
    let start = Bytes::default().u8(0).u8(station).u8(ALL_TRAFFIC).u8(queue).u8(IS_ON);
    start.u8(0).u8(channel).u8(WINDOW).zeros(4).0
}

pub fn helper_station() -> Vec<u8> {
    let start = Bytes::default().zeros(2).u16(u16::MAX).u32(HELPER_CONTEXT).zeros(8).u8(HELPER_STATION);
    start.zeros(23).u32(1 << HELPER_QUEUE).0
}

pub fn station_was_added(answer: &[u8]) -> bool {
    const IS_DONE: u8 = 1;
    answer.first() == Some(&IS_DONE)
}

pub fn radio_context(firmware: &Firmware, index: u32, channel: Channel, action: u32) -> Vec<u8> {
    let receivers = firmware.receivers() << 1 | 1 << 10 | 1 << 12;
    let start = Bytes::default().u32(index).u32(action).u32(0).u32(0);
    let start = start.u8(channel.is_2_ghz().into()).u8(channel.number).u8(0).u8(0);
    start.u32(firmware.senders()).u32(receivers).zeros(8).0
}

pub fn new_radio_context(firmware: &Firmware, index: u32, channel: Channel) -> Vec<u8> {
    radio_context(firmware, index, channel, ADD)
}

/// Only listens, for a little longer than the usual time between two beacons.
pub fn scan(firmware: &Firmware, channels: &[Channel]) -> Vec<u8> {
    const SENDING_MS: u8 = 10;
    const LISTENING_MS: u8 = 110;
    const PART_MS: u8 = 44;
    const MORE_MS: u8 = 90;
    const REPORTS_ALL: u32 = 1 << 0;
    const LISTENS: u32 = 1 << 1;
    const TELLS_END: u32 = 1 << 3;
    const STAYS_LONGER: u32 = 1 << 7;
    const BOTH_BANDS: u32 = 1;
    const TO_GROUPS: u32 = 1 << 2;
    const BEACONS: u32 = 1 << 6;
    const NUMBERS_FRAMES: u32 = 1 << 13;
    const WITHOUT_BLUETOOTH: u32 = 1 << 12;
    const SIX_MBIT: u32 = 13;
    const FIRST_SENDER: u32 = 1 << 14;
    const NAMES: usize = 20 * 34;
    const FIRST: u32 = 2;
    const ONCE: u32 = 1 << 28;
    const PROBE: usize = 4 * 4 + 512;
    let count = channels.len().min(firmware.most_scan_channels);
    let receivers = (firmware.receivers() * (1 << 1 | 1 << 4 | 1 << 7) | 1) as u16;
    let start = Bytes::default().zeros(4).u8(count as u8).u8(SENDING_MS).u8(LISTENING_MS).u8(PART_MS).u8(MORE_MS);
    let start = start.u8(0).u16(receivers).u32(REPORTS_ALL | LISTENS | TELLS_END | STAYS_LONGER).zeros(8);
    let start = start.u32(BOTH_BANDS).u32(TO_GROUPS | BEACONS);
    let start = (0..2).fold(start, |bytes, _| {
        let bytes = bytes.u32(NUMBERS_FRAMES | WITHOUT_BLUETOOTH).u32(SIX_MBIT | FIRST_SENDER);
        bytes.u8(HELPER_STATION).zeros(3)
    });
    let start = start.zeros(NAMES).u32(FIRST).u32(1).u32(0);
    let start = start.u16(0).u8(1).u8(1).zeros(4).u16(0).u16(1).u16(0).u16(1);
    let all =
        channels[..count].iter().fold(start, |bytes, channel| bytes.u32(ONCE).u16(channel.number.into()).u16(1).u32(0));
    all.zeros((firmware.most_scan_channels - count) * 12 + PROBE).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_have_the_sizes_that_the_firmware_expects() {
        assert_eq!(bluetooth().len(), 8);
        assert_eq!(gathering().len(), 92);
        assert_eq!(read_storage(1), [0, 0, 1, 0, 0, 0, 0, 8]);
        assert_eq!(queue(1, 1, 5), [0, 1, 8, 1, 1, 0, 5, 64, 0, 0, 0, 0]);
        let station = helper_station();
        assert_eq!((station.len(), station[4], station[16], station[40]), (44, 4, 1, 2));
    }

    #[test]
    fn an_answer_of_the_storage_has_its_length_in_front() {
        assert_eq!(read_answer(&[0, 0, 2, 0, 1, 0, 0, 0, 7, 8, 9]), Some(&[7, 8][..]));
        assert_eq!(read_answer(&[0, 0, 4, 0, 1, 0, 0, 0, 7, 8, 9]), None);
        assert_eq!(read_answer(&[0, 0, 2, 0, 1, 0, 5, 0, 7, 8]), None);
        assert_eq!(read_answer(&[0; 3]), None);
    }
}
