use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use wifi::commands::{DATA_QUEUE, GROUP_QUEUE, HELPER_QUEUE};

use super::copying::*;
use super::registers::*;
use super::rings::{Lengths, ReceiveRing, SendRing};
use crate::cpu;
use crate::cpu::msi;
use crate::once::Once;
use crate::pci::Device;
use crate::shared::Buffer;
use crate::{task, timer};

pub const COMMAND_QUEUE: usize = 0;
const COMMAND_CHANNEL: u32 = 7;
const FIRMWARE_PIECE: usize = 0x2_0000;
const LONGEST_COMMAND_MS: u64 = 1000;
const WANTED: u32 = HAS_STARTED | HAS_WOKEN | HAS_ANSWER | HAS_SENT | HAS_RECEIVED | SOFTWARE_ERROR | HARDWARE_ERROR;

static REGISTERS: Once<Registers> = Once::new();
static HAS_INTERRUPTS: AtomicBool = AtomicBool::new(false);

/// The card stays quiet until the task has looked at it.
unsafe extern "C" fn has_news(_: *mut cpu::Registers) {
    if let Some(registers) = REGISTERS.done() {
        registers.write(INTERRUPTS, 0);
        HAS_INTERRUPTS.store(true, Relaxed);
        super::wake();
    }
}

pub enum Failure {
    NoMemory,
    Stuck(&'static str),
    NoAnswer(u16),
    Refused(u16),
    Crashed([u32; 4]),
    NotHeard,
    NotAnswered,
    RefusedByNetwork(u16),
    ThrownOut(u16),
    WrongPassword,
    Unsafe,
}

impl fmt::Display for Failure {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NoMemory => out.write_str("no memory"),
            Self::Stuck(what) => write!(out, "the card does not {what}"),
            Self::NoAnswer(command) => write!(out, "no answer to command {command:#x}"),
            Self::Refused(command) => write!(out, "command {command:#x} was refused"),
            Self::NotHeard => out.write_str("the network is not there any more"),
            Self::NotAnswered => out.write_str("the network does not answer"),
            Self::RefusedByNetwork(why) => write!(out, "the network does not let this machine in, reason {why}"),
            Self::ThrownOut(why) => write!(out, "the network ended the connection, reason {why}"),
            Self::WrongPassword => out.write_str("the password is wrong"),
            Self::Unsafe => out.write_str("the network is not what it announces, so it is not used"),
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
    pub queue: u8,
    pub index: u8,
    has_failed: bool,
}

pub struct Card {
    pub registers: &'static Registers,
    pub receiving: ReceiveRing,
    pub commands: SendRing,
    pub helper: SendRing,
    pub frames: SendRing,
    pub groups: SendRing,
    pub lengths: Lengths,
    pub keep_warm: Buffer,
    pub firmware_piece: Buffer,
    pub scheduler: u32,
    pub errors: u32,
    events: VecDeque<Event>,
}

impl Card {
    pub fn new(registers: Registers, device: Device) -> Option<Self> {
        const LONGEST_FRAME: usize = 2048;
        const LONGEST_COMMAND: usize = 8192;
        let registers = REGISTERS.get(|| registers);
        msi::connect_only(device, Some(has_news));
        Some(Self {
            registers,
            receiving: ReceiveRing::new()?,
            commands: SendRing::new(COMMAND_QUEUE, 32, LONGEST_COMMAND)?,
            helper: SendRing::new(HELPER_QUEUE.into(), 1, LONGEST_FRAME)?,
            frames: SendRing::new(DATA_QUEUE.into(), 32, LONGEST_FRAME)?,
            groups: SendRing::new(GROUP_QUEUE.into(), 128, LONGEST_FRAME)?,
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

    pub fn sleep_until_news(&self, most_ms: u64) {
        const WITHOUT_INTERRUPTS_MS: u64 = 1;
        self.registers.write(INTERRUPTS, WANTED);
        task::sleep_until_woken(if HAS_INTERRUPTS.load(Relaxed) { most_ms } else { WITHOUT_INTERRUPTS_MS });
    }

    pub fn look(&mut self) -> Result<()> {
        let mut has_room = true;
        let cause = self.registers.read(CAUSE);
        self.registers.write(CAUSE, cause);
        self.registers.write(COPY_CAUSE, HAS_COPIED_RECEIVED);
        let events = &mut self.events;
        self.receiving.take(self.registers, |message| {
            let mut data = Vec::new();
            if data.try_reserve_exact(message.data.len()).is_err() || events.try_reserve(1).is_err() {
                has_room = false;
                return;
            }
            data.extend_from_slice(message.data);
            let (code, queue, index) = (message.code, message.queue, message.index);
            events.push_back(Event { code, data, queue, index, has_failed: message.has_failed() });
        });
        if cause & (SOFTWARE_ERROR | HARDWARE_ERROR) != 0 {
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
            let now = timer::ms();
            if now >= end {
                return Ok(None);
            }
            self.sleep_until_news(end - now);
        }
    }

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
        self.commands.put(&all, 0).ok_or(Failure::Refused(command))?;
        self.lengths.set(&self.commands, 0, 0);
        self.commands.send(self.registers);
        let answer = self
            .wait_for(LONGEST_COMMAND_MS, |event| (usize::from(event.queue), event.index) == (COMMAND_QUEUE, index))?;
        let answer = answer.ok_or(Failure::NoAnswer(command))?;
        if answer.has_failed { Err(Failure::Refused(command)) } else { Ok(answer.data) }
    }

    pub fn start_queue(&self, queue: u32, channel: u32) {
        const WINDOW: u32 = 64;
        let registers = self.registers;
        registers.write(NEXT_TO_SEND, queue << 8);
        registers.write_internal(queue_state(queue), QUEUE_CHANGES_STATE);
        registers.clear_internal(SCHEDULER_GROUPS, 1 << queue);
        registers.write_internal(queue_read(queue), 0);
        registers.write_memory(self.scheduler + CONTEXTS + queue * 8, [0, WINDOW << 16 | WINDOW].into_iter());
        let state = QUEUE_IS_ACTIVE | channel | QUEUE_HAS_WINDOW | QUEUE_CHANGES_ALL;
        registers.write_internal(queue_state(queue), state);
    }

    pub fn start_commands(&self) {
        let registers = self.registers;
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
