use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt;

use wifi::commands::HELPER_QUEUE;

use super::copying::*;
use super::registers::*;
use super::rings::{Lengths, ReceiveRing, SendRing};
use crate::shared::Buffer;
use crate::task::sleep_ms;
use crate::timer;

pub const COMMAND_QUEUE: usize = 0;
const COMMAND_CHANNEL: u32 = 7;
const FIRMWARE_PIECE: usize = 0x2_0000;
const LONGEST_COMMAND_MS: u64 = 1000;

pub enum Failure {
    NoMemory,
    Stuck(&'static str),
    NoAnswer(u16),
    Refused(u16),
    Crashed([u32; 4]),
}

impl fmt::Display for Failure {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NoMemory => out.write_str("no memory"),
            Self::Stuck(what) => write!(out, "the card does not {what}"),
            Self::NoAnswer(command) => write!(out, "no answer to command {command:#x}"),
            Self::Refused(command) => write!(out, "command {command:#x} was refused"),
            Self::Crashed([valid, error, first, second]) => {
                write!(out, "the firmware stopped: {valid} entries, error {error:#x}, {first:#x}, {second:#x}")
            }
        }
    }
}

pub type Result<T> = core::result::Result<T, Failure>;

pub struct Event {
    pub code: u8,
    pub data: Vec<u8>,
    answers: Option<u8>,
    has_failed: bool,
}

pub struct Card {
    pub registers: Registers,
    pub receiving: ReceiveRing,
    pub commands: SendRing,
    pub helper: SendRing,
    pub lengths: Lengths,
    pub keep_warm: Buffer,
    pub firmware_piece: Buffer,
    pub scheduler: u32,
    pub errors: u32,
    events: VecDeque<Event>,
}

impl Card {
    pub fn new(registers: Registers) -> Option<Self> {
        Some(Self {
            registers,
            receiving: ReceiveRing::new()?,
            commands: SendRing::new(COMMAND_QUEUE)?,
            helper: SendRing::new(HELPER_QUEUE.into())?,
            lengths: Lengths::new()?,
            keep_warm: Buffer::new(4096)?,
            firmware_piece: Buffer::new(FIRMWARE_PIECE)?,
            scheduler: 0,
            errors: 0,
            events: VecDeque::new(),
        })
    }

    pub fn forget_events(&mut self) {
        self.events.clear();
    }

    fn crash(&self) -> Failure {
        let mut words = [0; 4];
        if self.errors != 0 {
            self.registers.read_memory(self.errors, &mut words);
        }
        Failure::Crashed(words)
    }

    pub fn look(&mut self) -> Result<()> {
        let mut has_room = true;
        let events = &mut self.events;
        self.receiving.take(&self.registers, |message| {
            let mut data = Vec::new();
            if data.try_reserve_exact(message.data.len()).is_err() || events.try_reserve(1).is_err() {
                has_room = false;
                return;
            }
            data.extend_from_slice(message.data);
            let answers = (!message.is_by_itself()).then_some(message.index);
            events.push_back(Event { code: message.code, data, answers, has_failed: message.has_failed() });
        });
        if self.registers.read(CAUSE) & (SOFTWARE_ERROR | HARDWARE_ERROR) != 0 {
            return Err(self.crash());
        }
        if has_room { Ok(()) } else { Err(Failure::NoMemory) }
    }

    pub fn next_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    fn take(&mut self, is_wanted: impl Fn(&Event) -> bool) -> Option<Event> {
        let place = self.events.iter().position(is_wanted)?;
        self.events.remove(place)
    }

    pub fn wait_for(&mut self, most_ms: u64, is_wanted: impl Fn(&Event) -> bool) -> Result<Option<Event>> {
        let end = timer::ms() + most_ms;
        loop {
            self.look()?;
            if let Some(event) = self.take(&is_wanted) {
                return Ok(Some(event));
            }
            if timer::ms() >= end {
                return Ok(None);
            }
            sleep_ms(1);
        }
    }

    /// A command of a group has a longer head.
    pub fn command(&mut self, command: u16, parts: &[&[u8]]) -> Result<Vec<u8>> {
        let [code, group] = command.to_le_bytes();
        let index = self.commands.next();
        let len: usize = parts.iter().map(|part| part.len()).sum();
        let [low, high] = (len as u16).to_le_bytes();
        let head = [code, group, index, COMMAND_QUEUE as u8, low, high, 0, 0];
        let head = if group == 0 { &head[..4] } else { &head[..] };
        let mut all = Vec::new();
        all.try_reserve_exact(1 + parts.len()).map_err(|_| Failure::NoMemory)?;
        all.push(head);
        all.extend_from_slice(parts);
        self.commands.put(&all).ok_or(Failure::Refused(command))?;
        self.lengths.set(&self.commands, 0, 0);
        self.commands.send(&self.registers);
        let answer = self.wait_for(LONGEST_COMMAND_MS, |event| event.answers == Some(index))?;
        let answer = answer.ok_or(Failure::NoAnswer(command))?;
        if answer.has_failed { Err(Failure::Refused(command)) } else { Ok(answer.data) }
    }

    pub fn start_queue(&self, queue: u32, channel: u32) {
        const WINDOW: u32 = 64;
        let registers = &self.registers;
        registers.write(NEXT_TO_SEND, queue << 8);
        registers.write_internal(queue_state(queue), QUEUE_CHANGES_STATE);
        registers.clear_internal(SCHEDULER_GROUPS, 1 << queue);
        registers.write_internal(queue_read(queue), 0);
        registers.write_memory(self.scheduler + CONTEXTS + queue * 8, [0, WINDOW << 16 | WINDOW].into_iter());
        let state = QUEUE_IS_ACTIVE | channel | QUEUE_HAS_WINDOW | QUEUE_CHANGES_ALL;
        registers.write_internal(queue_state(queue), state);
    }

    pub fn start_commands(&self) {
        let registers = &self.registers;
        let size = (END_OF_CONTEXTS - CONTEXTS) as usize / 4;
        registers.write_memory(self.scheduler + CONTEXTS, core::iter::repeat_n(0, size));
        registers.write_internal(SCHEDULER_TABLE, (self.lengths.address() >> 10) as u32);
        registers.write_internal(SCHEDULER_CHAINS, 0);
        self.start_queue(COMMAND_QUEUE as u32, COMMAND_CHANNEL);
        registers.set_internal(SCHEDULER_ENABLED, 1 << COMMAND_QUEUE);
        registers.write_internal(SCHEDULER_CHANNELS, 0xFF);
        (0..CHANNELS).for_each(|channel| registers.write(send_config(channel), SENDS | HAS_CREDIT));
        registers.set(SEND_FIXES, TRIES_AGAIN);
        registers.clear_internal(LINK_STATE, NO_DEEP_LINK_SLEEP);
    }
}
