use alloc::vec::Vec;

use wifi::Address;
use wifi::channels::{Channel, allowed};
use wifi::commands::{self, ALL_TRAFFIC, Action, HELPER_QUEUE, HELPER_STATION};
use wifi::firmware::{Firmware, Image};
use wifi::frames::Announcement;
use wifi::modes::Mode;
use wifi::networks::Networks;
use wifi::received::{FRAME, HEARD, Heard, Received};

use super::boot;
use super::card::{Card, Failure, Result};
use super::registers::NEXT_TO_SEND;
use crate::pci::Device;
use crate::timer;

const HELPER_CHANNEL: u8 = 5;

pub struct Storage {
    pub address: Address,
    pub channels: Vec<Channel>,
    pub streams: u8,
}

struct RadioData {
    kind: u16,
    group: u16,
    data: Vec<u8>,
}

fn read_section(card: &mut Card, section: u16) -> Result<Vec<u8>> {
    let answer = card.command(commands::STORAGE, &[&commands::read_storage(section)])?;
    commands::read_answer(&answer).map(<[u8]>::to_vec).ok_or(Failure::Refused(commands::STORAGE))
}

fn read_storage(card: &mut Card, firmware: &Firmware) -> Result<Storage> {
    const HARDWARE: u16 = 0;
    const SOFTWARE: u16 = 1;
    const ADDRESS: usize = 0x15 * 2;
    let hardware = read_section(card, HARDWARE)?;
    let &[b, a, d, c, f, e] = hardware.get(ADDRESS..ADDRESS + 6).ok_or(Failure::Stuck("have an address"))? else {
        return Err(Failure::Stuck("have an address"));
    };
    let streams = firmware.senders().count_ones().min(firmware.receivers().count_ones()).min(2) as u8;
    Ok(Storage { address: [a, b, c, d, e, f], channels: allowed(&read_section(card, SOFTWARE)?), streams })
}

fn keep(all: &mut Vec<RadioData>, message: &[u8]) -> Option<()> {
    const FIRST_WITH_GROUPS: u16 = 4;
    let half = |at: usize| message.get(at..)?.first_chunk().map(|bytes| u16::from_le_bytes(*bytes));
    let (kind, len) = (half(0)?, usize::from(half(2)?));
    let group = if kind >= FIRST_WITH_GROUPS { half(4)? } else { 0 };
    let part = message.get(4..4 + len)?;
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.extend_from_slice(part);
    all.retain(|known| (known.kind, known.group) != (kind, group));
    all.try_reserve(1).ok()?;
    all.push(RadioData { kind, group, data });
    Some(())
}

fn measure(card: &mut Card, firmware: &Firmware) -> Result<Vec<RadioData>> {
    const RADIO_DATA: u8 = 0x6B;
    const IS_DONE: u8 = 0x04;
    const LONGEST_MS: u64 = 2000;
    card.command(commands::BLUETOOTH, &[&commands::bluetooth()])?;
    card.command(commands::GATHERING, &[&commands::gathering(false)])?;
    card.command(commands::SENDERS, &[&commands::senders(firmware)])?;
    card.command(commands::RADIO, &[&commands::radio(firmware, Image::First)])?;
    let mut all = Vec::new();
    loop {
        let event = card.wait_for(LONGEST_MS, |event| matches!(event.code, RADIO_DATA | IS_DONE))?;
        let event = event.ok_or(Failure::Stuck("finish measuring its radio"))?;
        if event.code == IS_DONE {
            break;
        }
        keep(&mut all, &event.data).ok_or(Failure::Stuck("send what it measured"))?;
    }
    all.sort_by_key(|data| (data.kind, data.group));
    if all.is_empty() { Err(Failure::Stuck("measure its radio")) } else { Ok(all) }
}

fn give(card: &mut Card, data: &RadioData) -> Result<()> {
    let head = [data.kind.to_le_bytes(), (data.data.len() as u16).to_le_bytes()].concat();
    card.command(commands::RADIO_DATA, &[&head, &data.data]).map(|_| ())
}

pub fn start_queue(card: &mut Card, queue: u8, station: u8, traffic: u8, channel: u8) -> Result<()> {
    card.registers.write(NEXT_TO_SEND, u32::from(queue) << 8);
    card.command(commands::QUEUE, &[&commands::queue(queue, station, traffic, channel, None)]).map(|_| ())
}

fn configure(card: &mut Card, firmware: &Firmware, radio: &[RadioData], first: Channel) -> Result<()> {
    const CONTEXTS: u32 = 3;
    card.command(commands::SENDERS, &[&commands::senders(firmware)])?;
    radio.iter().try_for_each(|data| give(card, data))?;
    card.command(commands::RADIO, &[&commands::radio(firmware, Image::Normal)])?;
    card.command(commands::BLUETOOTH, &[&commands::bluetooth()])?;
    card.command(commands::COMMAND_QUEUE, &[&[0; 4]])?;
    start_queue(card, HELPER_QUEUE, HELPER_STATION, ALL_TRAFFIC, HELPER_CHANNEL)?;
    let answer = card.command(commands::STATION, &[&commands::helper_station()])?;
    commands::station_was_added(&answer).then_some(()).ok_or(Failure::Refused(commands::STATION))?;
    for index in 0..CONTEXTS {
        card.command(
            commands::RADIO_CONTEXT,
            &[&commands::radio_context(firmware, index, first, &Mode::default(), Action::Add)],
        )?;
    }
    card.command(commands::HEAT, &[&[0; 4]])?;
    card.command(commands::POWER, &[&[0; 4]])?;
    card.command(commands::BEACON_FILTER, &[&[0; 44]])?;
    Ok(())
}

pub fn start(card: &mut Card, device: Device, firmware: &Firmware) -> Result<Storage> {
    boot::power_up(card, device)?;
    device.let_it_use_memory();
    boot::start(card, device, firmware, Image::First)?;
    let storage = read_storage(card, firmware)?;
    let first = *storage.channels.first().ok_or(Failure::Stuck("allow any channel"))?;
    let radio = measure(card, firmware)?;
    boot::power_down(card);
    boot::power_up(card, device)?;
    boot::start(card, device, firmware, Image::Normal)?;
    configure(card, firmware, &radio, first)?;
    Ok(storage)
}

pub fn scan(card: &mut Card, firmware: &Firmware, channels: &[Channel], networks: &mut Networks) -> Result<()> {
    const IS_DONE: [u8; 2] = [0xE7, 0x6D];
    const MOST_MS: u64 = 15_000;
    let end = timer::ms() + MOST_MS;
    card.command(commands::SCAN, &[&commands::scan(firmware, channels)])?;
    let mut heard = Heard::default();
    while timer::ms() < end {
        let Some(event) = card.wait_for(1000, |_| true)? else { continue };
        match event.code {
            HEARD => heard = Heard::read(&event.data).unwrap_or_default(),
            FRAME => {
                let frame = Received::read(&event.data).map(|received| received.frame);
                if let Some(seen) = frame.and_then(Announcement::read) {
                    networks.add(&seen, heard.channel, heard.signal).ok_or(Failure::NoMemory)?;
                }
            }
            code if IS_DONE.contains(&code) => return Ok(()),
            _ => {}
        }
    }
    Err(Failure::Stuck("finish looking for networks"))
}
