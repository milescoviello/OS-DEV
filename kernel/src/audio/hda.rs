mod codec;

use codec::{Codec, STREAM, TWO_CHANNELS_OF_16_BITS_AT_48_KHZ, find_output, turn_on};

use super::{PAGE, PAGES};
use crate::shared::{Buffer, Shared};
use crate::timer::poll;
use crate::{log, pci, task};

const INTEL: u16 = 0x8086;
const OLDER_CARDS: [u16; 2] = [0x2668, 0x293E];
const SOUND_CARD: [u8; 3] = [4, 3, 0];
const REGISTERS: u64 = 0x4000;
const ENTRY: usize = 16;
const MOST_MS: u64 = 100;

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
const USES_STREAM: u32 = STREAM << 20;

pub struct Device {
    registers: Shared,
    stream: usize,
    list: Buffer,
}

struct Commands<'a> {
    registers: &'a Shared,
    codec: u32,
}

impl Codec for Commands<'_> {
    fn ask(&mut self, node: u8, command: u32) -> u32 {
        let registers = self.registers;
        let status = || registers.read::<u16>(COMMAND_STATUS);
        poll(MOST_MS, || (status() & IS_BUSY == 0).then_some(()));
        registers.write(COMMAND_STATUS, status() | HAS_ANSWER);
        registers.write(COMMAND, self.codec << 28 | u32::from(node) << 20 | command);
        registers.write(COMMAND_STATUS, IS_BUSY);
        let answer =
            poll(MOST_MS, || (status() & (HAS_ANSWER | IS_BUSY) == HAS_ANSWER).then(|| registers.read(ANSWER)));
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

impl Device {
    pub fn find(pages: &Buffer) -> Option<Self> {
        const CODECS_NEED_MS: u64 = 10;
        let card =
            pci::find_class(SOUND_CARD).or_else(|| OLDER_CARDS.into_iter().find_map(|id| pci::find(INTEL, id)))?;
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
        task::sleep_ms(CODECS_NEED_MS);
        let codecs: u16 = registers.read(CODECS);
        if codecs == 0 {
            log!("[hda] no codec responded (STATESTS=0)");
            return None;
        }
        let codec = codecs.trailing_zeros();
        let features: u16 = registers.read(FEATURES);
        let (inputs, outputs) = (usize::from(features >> 8 & 15), features >> 12 & 15);
        let mut commands = Commands { registers: &registers, codec };
        let maker = commands.maker();
        log!(
            "[hda] STATESTS={codecs:x} codec={codec} vendor={:04x}:{:04x} iss={inputs} oss={outputs}",
            maker >> 16,
            maker & 0xFFFF
        );
        let Some(output) = find_output(&mut commands) else {
            log!("[hda] no output path");
            return None;
        };
        turn_on(&mut commands, &output);
        let list = Buffer::new(PAGES * ENTRY)?;
        for page in 0..PAGES {
            list.write(page * ENTRY, pages.address() + (page * PAGE) as u64);
            list.write(page * ENTRY + 8, PAGE as u32);
        }
        log!(
            "[ ok ] HDA audio: BAR0={start:x} codec={codec} dac={} pin={} (stream tag {STREAM})",
            output.converter,
            output.pin
        );
        Some(Self { registers, stream: FIRST_STREAM + inputs * STREAM_SIZE, list })
    }

    fn set_control(&self, value: u8) {
        self.registers.write(self.stream + STREAM_CONTROL, value);
    }

    fn wait_for_control(&self, bit: u8, is_set: bool) {
        let control = || self.registers.read::<u8>(self.stream + STREAM_CONTROL);
        poll(MOST_MS, || ((control() & bit != 0) == is_set).then_some(()));
    }

    pub fn start(&self) {
        self.stop();
        self.wait_for_control(RUNS, false);
        self.set_control(RESETS);
        self.wait_for_control(RESETS, true);
        self.set_control(0);
        self.wait_for_control(RESETS, false);
        let address = self.list.address();
        self.registers.write(self.stream + LIST, address as u32);
        self.registers.write(self.stream + LIST + 4, (address >> 32) as u32);
        self.registers.write(self.stream + LEN, (PAGES * PAGE) as u32);
        self.registers.write(self.stream + LAST_ENTRY, PAGES as u16 - 1);
        self.registers.write(self.stream + STREAM_FORMAT, TWO_CHANNELS_OF_16_BITS_AT_48_KHZ as u16);
        self.registers.write(self.stream + STREAM_CONTROL, USES_STREAM | u32::from(RUNS));
    }

    pub fn stop(&self) {
        self.set_control(0);
    }

    pub fn page_playing(&self) -> usize {
        self.state().1 as usize / PAGE % PAGES
    }

    pub fn state(&self) -> (u32, u32) {
        (self.registers.read(self.stream + STREAM_CONTROL), self.registers.read(self.stream + POSITION))
    }
}
