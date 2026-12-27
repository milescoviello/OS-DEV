use alloc::vec::Vec;

use crate::Address;
use crate::bytes::Bytes;
use crate::channels::Channel;
use crate::firmware::{Firmware, Image};
use crate::groups::REMINDER;
use crate::handshake::{GroupKey, Key};
use crate::modes::Mode;
use crate::pace::{FIRST_SENDER, slowest};

pub const RADIO_CONTEXT: u16 = 0x08;
pub const KEY: u16 = 0x17;
pub const STATION: u16 = 0x18;
pub const NO_STATION: u16 = 0x19;
pub const SEND: u8 = 0x1C;
pub const QUEUE: u16 = 0x1D;
pub const NETWORK: u16 = 0x28;
pub const STAYS_ON_CHANNEL: u16 = 0x29;
pub const BINDING: u16 = 0x2B;
pub const TIME_SHARES: u16 = 0x2C;
pub const RATES: u16 = 0x4E;
pub const SCAN: u16 = 0x51;
pub const RADIO: u16 = 0x6A;
pub const RADIO_DATA: u16 = 0x6C;
pub const POWER: u16 = 0x77;
pub const HEAT: u16 = 0x7E;
pub const STORAGE: u16 = 0x88;
pub const SENDERS: u16 = 0x98;
pub const BLUETOOTH: u16 = 0x9B;
pub const NETWORK_POWER: u16 = 0xA9;
pub const GROUPS: u16 = 0xD0;
pub const GATHERING: u16 = 0xD1;
pub const BEACON_FILTER: u16 = 0xD2;
pub const COMMAND_QUEUE: u16 = 0x500;

pub const HELPER_STATION: u8 = 1;
pub const HELPER_QUEUE: u8 = 1;
const HELPER_CONTEXT: u32 = 4;
pub const ALL_TRAFFIC: u8 = 8;
pub const DATA_TRAFFIC: u8 = 0;
pub const DATA_QUEUE: u8 = 5;
pub const GROUP_QUEUE: u8 = 10;
pub const GROUP_WAS_CONFIRMED: u8 = 0xC5;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Add = 1,
    Change = 2,
    Remove = 3,
}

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

pub fn gathering(is_joined: bool) -> Vec<u8> {
    const ON: u32 = 1;
    const OFF: u32 = 3;
    const KINDS: usize = 5;
    const TO_GROUPS: usize = 2;
    const LONG_US: u32 = 1_000_000;
    let (state, most) = if is_joined { (ON, 4096) } else { (OFF, 8192) };
    let start = Bytes::default().u32(state).u32(4096).u32(most);
    let long = (0..KINDS * 2).fold(start, |bytes, _| bytes.u32(LONG_US));
    let limits_us = |kind| match (is_joined, kind) {
        (false, _) => [400, 160],
        (true, TO_GROUPS) => [10016, 2016],
        (true, _) => [2016, 320],
    };
    (0..KINDS).map(limits_us).fold(long, |bytes, [oldest, idle]| bytes.u32(oldest).u32(idle)).0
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

pub fn queue(queue: u8, station: u8, traffic: u8, channel: u8, first_of_groups: Option<u16>) -> Vec<u8> {
    const WINDOW: u8 = 64;
    const IS_ON: u8 = 1;
    let start = Bytes::default().u8(0).u8(station).u8(traffic).u8(queue).u8(IS_ON);
    start.u8(first_of_groups.is_some().into()).u8(channel).u8(WINDOW).u16(first_of_groups.unwrap_or(0)).zeros(2).0
}

pub fn helper_station() -> Vec<u8> {
    let start = Bytes::default().zeros(2).u16(u16::MAX).u32(HELPER_CONTEXT).zeros(8).u8(HELPER_STATION);
    start.zeros(23).u32(1 << HELPER_QUEUE).0
}

pub fn station_was_added(answer: &[u8]) -> bool {
    const IS_DONE: u8 = 1;
    answer.first() == Some(&IS_DONE)
}

pub fn radio_context(firmware: &Firmware, index: u32, channel: Channel, mode: &Mode, action: Action) -> Vec<u8> {
    let count = u32::from(mode.streams.max(1));
    let receivers = firmware.receivers() << 1 | count << 10 | count << 12;
    let start = Bytes::default().u32(index).u32(action as u32).u32(0).u32(0);
    let start = start.u8(channel.is_2_ghz().into()).u8(channel.number).u8(mode.width as u8).u8(mode.place_of_first);
    start.u32(firmware.senders()).u32(receivers).zeros(8).0
}

/// The first radio context and the first network belong together.
pub fn binding(action: Action) -> Vec<u8> {
    Bytes::default().u32(0).u32(action as u32).u32(0).u32(u32::MAX).u32(u32::MAX).u32(0).0
}

pub fn time_shares() -> Vec<u8> {
    const ALL: u32 = 128;
    let start = Bytes::default().u32(0).u32(ALL).u32(0);
    (1..4).fold(start, |bytes, _| bytes.u32(u32::MAX).zeros(8)).0
}

#[derive(Clone, Copy, Default)]
pub struct Beat {
    pub arrived_us: u32,
    pub clock_us: u64,
    pub interval: u32,
    pub until_delivery: u32,
    pub beacons_per_delivery: u32,
}

#[derive(Clone, Copy)]
pub struct Joined {
    pub number: u16,
    pub beat: Beat,
    pub mode: Mode,
}

pub fn network(action: Action, own: Address, other: Address, joined: Option<Joined>) -> Vec<u8> {
    const MACHINE: u32 = 5;
    const SLOW_RATES: u32 = 0xF;
    const FAST_RATES: u32 = 0b1_0101;
    const SHORT_SLOTS: u32 = 1 << 4;
    const TO_GROUPS: u32 = 1 << 2;
    const BEACONS: u32 = 1 << 6;
    const LONGEST: usize = 48;
    const US_PER_UNIT: u32 = 1024;
    const PROTECTS: u32 = 1 << 23 | 1 << 24;
    const HAS_PRIORITIES: u32 = 1 << 0;
    const IS_HIGH: u32 = 1 << 1;
    let mode = joined.map(|joined| joined.mode).unwrap_or_default();
    let protection = if mode.needs_protection { PROTECTS } else { 0 };
    let kind = if mode.has_priorities() { HAS_PRIORITIES | IS_HIGH } else { 0 };
    let filter = TO_GROUPS | if joined.is_some() { 0 } else { BEACONS };
    let start = Bytes::default().u32(0).u32(action as u32).u32(MACHINE).u32(0).all(&own).u16(0).all(&other).u16(0);
    let start = start.u32(SLOW_RATES).u32(FAST_RATES).u32(protection).u32(0).u32(SHORT_SLOTS).u32(filter).u32(kind);
    let queues = [(15, 1023, 7, 0), (15, 1023, 3, 0), (7, 15, 2, 3008), (3, 7, 2, 1504)];
    let start = queues.into_iter().enumerate().fold(start, |bytes, (index, (least, most, gap, time_us))| {
        bytes.u16(least).u16(most).u8(gap).u8(1 << index).u16(time_us)
    });
    let start = start.zeros(8);
    let Some(Joined { number, beat, .. }) = joined else { return start.zeros(LONGEST).0 };
    let part_of_one = |value: u32| u32::MAX.checked_div(value).unwrap_or(0);
    let until_delivery_us = beat.until_delivery * beat.interval * US_PER_UNIT;
    let per_delivery = beat.interval * beat.beacons_per_delivery;
    let clock = beat.clock_us + u64::from(until_delivery_us);
    let start = start.u32(1).u32(beat.arrived_us.wrapping_add(until_delivery_us)).all(&clock.to_le_bytes());
    let start = start.u32(beat.interval).u32(part_of_one(beat.interval)).u32(per_delivery);
    start.u32(part_of_one(per_delivery)).u32(10).u32(number.into()).u32(beat.arrived_us).zeros(4).0
}

pub fn station(other: Address, is_new: bool, mode: &Mode) -> Vec<u8> {
    const WIDTH_AND_STREAMS: u32 = 3 << 26 | 3 << 28;
    const GROUPS: u32 = 7 << 19 | 7 << 23;
    const TWO_STREAMS: u32 = 1 << 28;
    const LONGEST_GROUP: u8 = 3;
    const CHANGES_QUEUES: u8 = 1 << 7 | 1 << 1;
    let streams = if mode.streams > 1 { TWO_STREAMS } else { 0 };
    let groups = u32::from(mode.longest_group.min(LONGEST_GROUP)) << 19 | u32::from(mode.between_frames) << 23;
    let state = streams | (mode.width as u32) << 26 | groups;
    let known = WIDTH_AND_STREAMS | if mode.has_priorities() { GROUPS } else { 0 };
    let start = Bytes::default().u8((!is_new).into()).u8(0).u16(u16::MAX).u32(0);
    let start = if is_new { start.all(&other) } else { start.zeros(6) };
    let start = start.u16(0).u8(0).u8(if is_new { 0 } else { CHANGES_QUEUES }).u16(0).u32(state).u32(known);
    start.zeros(12).u32(1 << DATA_QUEUE).0
}

fn change_groups(what: u8, starts: u8, ends: u8, first: u16) -> Vec<u8> {
    const CHANGES: u8 = 1;
    let start = Bytes::default().u8(CHANGES).zeros(3).u32(0).zeros(8).u8(0).u8(what).zeros(2 + 8);
    start.u8(starts).u8(ends).u16(first).zeros(8 + 4).0
}

pub fn take_groups(traffic: u8, first: u16) -> Vec<u8> {
    const ADDS: u8 = 1 << 3;
    change_groups(ADDS, traffic, 0, first)
}

pub fn send_groups(traffic: u8, is_on: bool) -> Vec<u8> {
    const CHANGES: u8 = 1;
    const CHANGES_QUEUES: u8 = 1 << 7 | 1 << 1;
    let without_groups = if is_on { !(1 << traffic) } else { u16::MAX };
    let start = Bytes::default().u8(CHANGES).u8(0).u16(without_groups).u32(0).zeros(8).u8(0).u8(CHANGES_QUEUES);
    start.zeros(2 + 8 + 4 + 8).u32(1 << DATA_QUEUE | 1 << GROUP_QUEUE).0
}

pub fn end_groups(traffic: u8) -> Vec<u8> {
    const REMOVES: u8 = 1 << 4;
    change_groups(REMOVES, 0, traffic, 0)
}

/// Without this the card may be on another channel when the answer comes.
pub fn stay_on_channel(units: u32) -> Vec<u8> {
    const LONGEST_DELAY: u32 = 50;
    const TELLS_START_AND_END: u16 = 0b11;
    const AT_ONCE: u16 = 1 << 11;
    let start = Bytes::default().u32(0).u32(Action::Add as u32).u32(0).u32(0).u32(LONGEST_DELAY).u32(0);
    start.u32(1).u32(units).u8(1).u8(0).u16(TELLS_START_AND_END | AT_ONCE).0
}

pub fn network_power() -> Vec<u8> {
    const ALIVE_EVERY_S: u16 = 25;
    Bytes::default().u32(0).u16(0).u16(ALIVE_EVERY_S).zeros(32).0
}

pub fn all_groups(other: Address) -> Vec<u8> {
    Bytes::default().all(&[1, 0, 0, 1]).all(&other).zeros(2).0
}

fn key(place: u8, flags: u16, key: &Key) -> Vec<u8> {
    const AES: u16 = 2;
    const OF_STATION: u16 = 1 << 3;
    Bytes::default().u8(0).u8(place).u16(AES | OF_STATION | flags).all(key).zeros(44).0
}

pub fn pair_key(pair: &Key) -> Vec<u8> {
    key(0, 0, pair)
}

pub fn group_key(group: &GroupKey) -> Vec<u8> {
    const TO_GROUPS: u16 = 1 << 14;
    key(group.index, TO_GROUPS | u16::from(group.index) << 8, &group.key)
}

pub struct Sending<'a> {
    pub queue: u8,
    pub index: u8,
    pub address: u64,
    pub head: &'a [u8],
    pub body_len: usize,
    pub key: Option<&'a Key>,
    pub channel: Channel,
}

pub fn send(sending: &Sending) -> Vec<u8> {
    const NOTES: u64 = 4 + 8;
    const WANTS_ANSWER: u32 = 1 << 3;
    const USES_RATES: u32 = 1 << 4;
    const WITHOUT_BLUETOOTH: u32 = 1 << 12;
    const NUMBERS_FRAMES: u32 = 1 << 13;
    const AES: u8 = 2;
    const FOREVER: u32 = u32::MAX;
    const TRIES_ASKING: u8 = 60;
    const IS_DATA: u8 = 0x08;
    const HAS_PRIORITY: u8 = 0x80;
    const REMINDS: u32 = 1 << 6;
    const HAS_FILLED_HEAD: u32 = 1 << 20;
    const FILLS_HEAD: u16 = 1 << 13;
    const TO_ALL: u8 = 1 << 0;
    let &Sending { queue, index, address, head, body_len, key, channel } = sending;
    let (is_data, has_priority) = (head[0] & 0xF == IS_DATA, head[0] & HAS_PRIORITY != 0);
    let is_to_all = head[4] & TO_ALL != 0;
    let is_reminder = head[0] == REMINDER;
    let flags = WITHOUT_BLUETOOTH | if is_reminder { REMINDS } else { 0 };
    let flags = flags | if is_data && has_priority { 0 } else { NUMBERS_FRAMES };
    let filled = head.len().next_multiple_of(4) - head.len();
    let (flags, fills) = if filled > 0 { (flags | HAS_FILLED_HEAD, FILLS_HEAD) } else { (flags, 0) };
    let flags = flags | if is_to_all { 0 } else { WANTS_ANSWER } | if is_data { USES_RATES } else { 0 };
    let (tries, traffic, stays_awake) = match () {
        () if is_data => (15, DATA_TRAFFIC, 0),
        () if is_reminder => (60, DATA_TRAFFIC, 0),
        () => (3, ALL_TRAFFIC, 3),
    };
    let notes = address + NOTES;
    let start = Bytes::default().u8(SEND).u8(0).u8(index).u8(queue);
    let start = start.u16((head.len() + body_len) as u16).u16(fills).u32(flags).u32(0).u32(slowest(channel)).u8(0);
    let start = start.u8(if key.is_some() { AES } else { 0 }).u16(0).all(key.unwrap_or(&[0; 16])).u32(0);
    let start = start.u32(FOREVER).u32(notes as u32).u8((notes >> 32) as u8).u8(TRIES_ASKING).u8(tries).u8(traffic);
    start.u16(stays_awake).u16(0).all(head).zeros(filled).0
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
    const NAMES: usize = 20 * 34;
    const FIRST: u32 = 2;
    const ONCE: u32 = 1 << 28;
    const PROBE: usize = 4 * 4 + 512;
    let count = channels.len().min(firmware.most_scan_channels);
    let receivers = ((firmware.receivers() * (1 << 1 | 1 << 4 | 1 << 7)) | 1) as u16;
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
    use crate::modes::Width;

    #[test]
    fn commands_have_the_sizes_that_the_firmware_expects() {
        assert_eq!(bluetooth().len(), 8);
        assert_eq!((gathering(false).len(), gathering(true).len()), (92, 92));
        assert_eq!(read_storage(1), [0, 0, 1, 0, 0, 0, 0, 8]);
        assert_eq!(queue(1, 1, ALL_TRAFFIC, 5, None), [0, 1, 8, 1, 1, 0, 5, 64, 0, 0, 0, 0]);
        assert_eq!(queue(10, 0, 0, 1, Some(0x123)), [0, 0, 0, 10, 1, 1, 1, 64, 0x23, 1, 0, 0]);
        let station = helper_station();
        assert_eq!((station.len(), station[4], station[16], station[40]), (44, 4, 1, 2));
        let mode = Mode::default();
        let joined = Some(Joined { number: 5, beat: Beat { interval: 100, ..Beat::default() }, mode });
        assert_eq!([None, joined].map(|joined| network(Action::Add, [1; 6], [2; 6], joined).len()), [148, 148]);
        assert_eq!((super::station([2; 6], true, &mode).len(), take_groups(0, 5).len()), (44, 44));
        assert_eq!((binding(Action::Add).len(), time_shares().len(), stay_on_channel(500).len()), (24, 48, 36));
        assert_eq!((network_power().len(), all_groups([2; 6]).len(), pair_key(&[1; 16]).len()), (40, 12, 64));
    }

    #[test]
    fn a_frame_gets_a_command_in_front() {
        let channel = Channel { number: 1, is_quiet: false, widest: Width::Mhz20 };
        let head = [&[8, 0x41, 0, 0][..], &[2; 20]].concat();
        let key = [7; 16];
        let sending = Sending {
            queue: DATA_QUEUE,
            index: 9,
            address: 0x3_0000_1000,
            head: &head,
            body_len: 100,
            key: Some(&key),
            channel,
        };
        let command = send(&sending);
        assert_eq!((command.len(), &command[..4]), (4 + 56 + 24, &[SEND, 0, 9, DATA_QUEUE][..]));
        assert_eq!((&command[4..6], command[21], &command[24..40]), (&[124, 0][..], 2, &key[..]));
        assert_eq!((&command[48..52], command[52]), (&[0x0C, 0x10, 0, 0][..], 3), "where the card notes its tries");
        assert_eq!(&command[60..], head);
        let reminder = send(&Sending { head: &[&[REMINDER][..], &[0; 15]].concat(), key: None, ..sending });
        assert_eq!((reminder.len(), reminder[8], reminder[54]), (4 + 56 + 16, 0x48, 60));
        let with_priority = [&[0x88][..], &[0; 25]].concat();
        let command = send(&Sending { head: &with_priority, ..sending });
        assert_eq!((command.len(), command[60 + 26..].iter().sum::<u8>()), (4 + 56 + 28, 0));
        assert_eq!((&command[4..8], command[10] >> 4 & 1), (&[126, 0, 0, 0x20][..], 1), "the head is filled up");
    }

    #[test]
    fn an_answer_of_the_storage_has_its_length_in_front() {
        assert_eq!(read_answer(&[0, 0, 2, 0, 1, 0, 0, 0, 7, 8, 9]), Some(&[7, 8][..]));
        assert_eq!(read_answer(&[0, 0, 4, 0, 1, 0, 0, 0, 7, 8, 9]), None);
        assert_eq!(read_answer(&[0, 0, 2, 0, 1, 0, 5, 0, 7, 8]), None);
        assert_eq!(read_answer(&[0; 3]), None);
    }
}
