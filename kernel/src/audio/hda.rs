mod codec;

use codec::{Codec, Plug, Route, Routes, TWO_CHANNELS_OF_16_BITS_AT_48_KHZ, find_routes, wake};

use super::{Direction, Frame, PAGE, PAGES};
use crate::shared::{Buffer, Shared};
use crate::timer::poll;
use crate::{log, pci, task};

const INTEL: u16 = 0x8086;
const OLDER_CARDS: [u16; 2] = [0x2668, 0x293E];
const SOUND_CARD: [u8; 3] = [4, 3, 0];
const REGISTERS: u64 = 0x4000;
const ENTRY: usize = 16;
const MOST_MS: u64 = 100;
const MOST_CODECS: u32 = 15;

const FEATURES: usize = 0x00;
const CONTROL: usize = 0x08;
const IS_UP: u32 = 1 << 0;
const CODECS: usize = 0x0E;
const COMMAND: usize = 0x60;
const ANSWER: usize = 0x64;
const COMMAND_STATUS: usize = 0x68;
const IS_BUSY: u16 = 1 << 0;
const HAS_ANSWER: u16 = 1 << 1;

const FIRST_STREAM: usize = 0x80;
const STREAM_SIZE: usize = 0x20;
const STREAM_CONTROL: usize = 0x00;
const POSITION: usize = 0x04;
const LEN: usize = 0x08;
const LAST_ENTRY: usize = 0x0C;
const STREAM_FORMAT: usize = 0x12;
const LIST: usize = 0x18;
const RESETS: u8 = 1 << 0;
const RUNS: u8 = 1 << 1;
const STREAM_NUMBER: u32 = 20;

const PLAYS: u32 = 1;
const RECORDS: u32 = 2;

struct Stream {
    at: usize,
    number: u32,
    list: Buffer,
}

pub struct Device {
    registers: Shared,
    codec: u32,
    group: u8,
    routes: Routes,
    has_headphones: Option<bool>,
    output: Stream,
    input: Option<Stream>,
}

struct Commands<'a> {
    registers: &'a Shared,
    codec: u32,
    most_ms: u64,
}

impl Codec for Commands<'_> {
    fn ask(&mut self, node: u8, command: u32) -> u32 {
        let registers = self.registers;
        let status = || registers.read::<u16>(COMMAND_STATUS);
        poll(self.most_ms, || (status() & IS_BUSY == 0).then_some(()));
        registers.write(COMMAND_STATUS, status() | HAS_ANSWER);
        registers.write(COMMAND, self.codec << 28 | u32::from(node) << 20 | command);
        registers.write(COMMAND_STATUS, IS_BUSY);
        let answer =
            poll(self.most_ms, || (status() & (HAS_ANSWER | IS_BUSY) == HAS_ANSWER).then(|| registers.read(ANSWER)));
        answer.unwrap_or(0)
    }
}

fn restart(registers: &Shared) -> Option<()> {
    let is_up = || registers.read::<u32>(CONTROL) & IS_UP != 0;
    registers.write(CONTROL, registers.read::<u32>(CONTROL) & !IS_UP);
    poll(MOST_MS, || (!is_up()).then_some(()));
    registers.write(CONTROL, registers.read::<u32>(CONTROL) | IS_UP);
    poll(MOST_MS, || is_up().then_some(()))
}

/// The cards of Intel's chipsets start with reads that pass by the caches of the CPU.
fn read_through_caches(card: pci::Device) {
    const MEMORY_SETTINGS: u8 = 0x78;
    const PASSES_BY_CACHES: u16 = 1 << 11;
    if card.read(0) as u16 == INTEL {
        card.write_u16(MEMORY_SETTINGS, card.read_u16(MEMORY_SETTINGS) & !PASSES_BY_CACHES);
    }
}

impl Stream {
    fn new(index: usize, number: u32, pages: &Buffer) -> Option<Self> {
        let list = Buffer::new(PAGES * ENTRY)?;
        for page in 0..PAGES {
            list.write(page * ENTRY, pages.address() + (page * PAGE) as u64);
            list.write(page * ENTRY + 8, PAGE as u32);
        }
        Some(Self { at: FIRST_STREAM + index * STREAM_SIZE, number, list })
    }

    fn wait_for_control(&self, registers: &Shared, bit: u8, is_set: bool) {
        let control = || registers.read::<u8>(self.at + STREAM_CONTROL);
        poll(MOST_MS, || ((control() & bit != 0) == is_set).then_some(()));
    }

    fn start(&self, registers: &Shared) {
        let control = self.at + STREAM_CONTROL;
        self.stop(registers);
        self.wait_for_control(registers, RUNS, false);
        registers.write(control, RESETS);
        self.wait_for_control(registers, RESETS, true);
        registers.write(control, 0u8);
        self.wait_for_control(registers, RESETS, false);
        let address = self.list.address();
        registers.write(self.at + LIST, address as u32);
        registers.write(self.at + LIST + 4, (address >> 32) as u32);
        registers.write(self.at + LEN, (PAGES * PAGE) as u32);
        registers.write(self.at + LAST_ENTRY, PAGES as u16 - 1);
        registers.write(self.at + STREAM_FORMAT, TWO_CHANNELS_OF_16_BITS_AT_48_KHZ as u16);
        registers.write(control, self.number << STREAM_NUMBER | u32::from(RUNS));
    }

    fn stop(&self, registers: &Shared) {
        registers.write(self.at + STREAM_CONTROL, 0u8);
    }

    fn position(&self, registers: &Shared) -> usize {
        registers.read::<u32>(self.at + POSITION) as usize
    }
}

fn open(card: pci::Device) -> Option<Shared> {
    const CODECS_NEED_MS: u64 = 10;
    card.enable_registers();
    let Some(start) = card.memory_64(0) else {
        log!("[hda] BAR0 not assigned");
        return None;
    };
    // SAFETY: these are the registers of the sound card, which only this driver uses.
    let registers = unsafe { Shared::registers(start..start + REGISTERS) };
    if restart(&registers).is_none() {
        log!("[hda] controller reset timeout");
        return None;
    }
    card.let_it_use_memory();
    read_through_caches(card);
    task::sleep_ms(CODECS_NEED_MS);
    Some(registers)
}

impl Device {
    /// A laptop has a card for its speakers and another for the sound of a monitor.
    pub fn find(pages: &Buffer, recorded: &Buffer) -> Option<Self> {
        let is_card = |found: &&pci::Found| {
            [found.class_id, found.subclass, found.prog_if] == SOUND_CARD
                || found.vendor_id == INTEL && OLDER_CARDS.contains(&found.device_id)
        };
        let cards = pci::found().iter().filter(is_card).map(pci::of);
        let device =
            cards.filter_map(|card| Self::on(card, pages, recorded)).max_by_key(|device| device.best_plug())?;
        device.connect();
        Some(device)
    }

    fn on(card: pci::Device, pages: &Buffer, recorded: &Buffer) -> Option<Self> {
        let registers = open(card)?;
        let codecs: u16 = registers.read(CODECS);
        if codecs == 0 {
            log!("[hda] no codec responded (STATESTS=0)");
            return None;
        }
        let features: u16 = registers.read(FEATURES);
        let (inputs, outputs) = (usize::from(features >> 8 & 15), features >> 12 & 15);
        let (codec, group, routes) = (0..MOST_CODECS).filter(|codec| codecs >> codec & 1 != 0).find_map(|codec| {
            let mut commands = Commands { registers: &registers, codec, most_ms: MOST_MS };
            let maker = commands.maker();
            log!(
                "[hda] STATESTS={codecs:x} codec={codec} vendor={:04x}:{:04x} iss={inputs} oss={outputs}",
                maker >> 16,
                maker & 0xFFFF
            );
            let group = commands.group()?;
            wake(&mut commands, group);
            let routes = find_routes(&mut commands, group);
            routes.iter().flatten().any(|route| route.direction() == Direction::Out).then_some((codec, group, routes))
        })?;
        let input = if inputs == 0 { None } else { Some(Stream::new(0, RECORDS, recorded)?) };
        let output = Stream::new(inputs, PLAYS, pages)?;
        Some(Self { registers, codec, group, routes, has_headphones: None, output, input })
    }

    fn commands(&self) -> Commands<'_> {
        Commands { registers: &self.registers, codec: self.codec, most_ms: MOST_MS }
    }

    fn outputs(&self) -> impl Iterator<Item = &Route> {
        self.routes.iter().flatten().filter(|route| route.direction() == Direction::Out)
    }

    fn best_plug(&self) -> Option<Plug> {
        self.outputs().map(|route| route.plug).max()
    }

    fn connect(&self) {
        for route in self.outputs() {
            route.connect(&mut self.commands(), self.group, PLAYS);
        }
        for Route { plug, pin, converter, .. } in self.routes.iter().flatten() {
            log!("[ ok ] HDA audio: codec={} pin={pin} converter={converter} is {plug:?}", self.codec);
        }
    }

    /// Runs in the interrupt of the timer, so a codec that does not answer must not hold it up.
    pub fn look_at_jacks(&mut self) {
        const MOST_MS_IN_INTERRUPT: u64 = 1;
        let mut commands = Commands { most_ms: MOST_MS_IN_INTERRUPT, ..self.commands() };
        let is_headphones = |route: &&Route| route.plug == Plug::Headphones && route.tells_presence;
        let has_headphones = self.outputs().filter(is_headphones).any(|route| route.is_present(&mut commands));
        if self.has_headphones == Some(has_headphones) {
            return;
        }
        for speaker in self.outputs().filter(|route| route.plug == Plug::Speaker) {
            if has_headphones { speaker.close(&mut commands) } else { speaker.open(&mut commands) }
        }
        self.has_headphones = Some(has_headphones);
    }

    pub fn start(&self) {
        self.output.start(&self.registers);
    }

    pub fn stop(&self) {
        self.output.stop(&self.registers);
    }

    pub fn frame_playing(&self) -> usize {
        self.output.position(&self.registers) / size_of::<Frame>()
    }

    pub fn state(&self) -> (u32, usize) {
        let control = self.registers.read(self.output.at + STREAM_CONTROL);
        (control, self.output.position(&self.registers))
    }

    pub fn can_record(&self) -> bool {
        self.input.is_some() && self.inputs().next().is_some()
    }

    fn inputs(&self) -> impl Iterator<Item = &Route> {
        self.routes.iter().flatten().filter(|route| route.direction() == Direction::In)
    }

    pub fn start_recording(&self) -> Option<()> {
        let input = self.input.as_ref()?;
        let mut commands = self.commands();
        let is_plugged = |route: &&Route| route.tells_presence && route.is_present(&mut self.commands());
        let route = self.inputs().find(is_plugged).or_else(|| self.inputs().max_by_key(|route| route.plug))?;
        route.connect(&mut commands, self.group, RECORDS);
        input.start(&self.registers);
        Some(())
    }

    pub fn stop_recording(&self) {
        if let Some(input) = &self.input {
            input.stop(&self.registers);
        }
    }

    pub fn bytes_recorded(&self) -> usize {
        self.input.as_ref().map_or(0, |input| input.position(&self.registers))
    }
}
