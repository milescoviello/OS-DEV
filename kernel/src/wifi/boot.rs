use wifi::firmware::{Firmware, Image, Section};

use super::card::{Card, Failure, Result};
use super::copying::*;
use super::registers::*;
use super::rings::ReceiveRing;
use crate::log;
use crate::pci::Device;
use crate::shared::Buffer;
use crate::task::sleep_ms;

const ALIVE: u8 = 0x01;

fn take_over(registers: &Registers) -> Option<()> {
    registers.set(CONFIG, IS_OURS);
    registers.wait_for(CONFIG, IS_OURS, IS_OURS, 1)?;
    registers.set(MAILBOX, DRIVER_IS_THERE);
    Some(())
}

/// The management engine of the machine can hold the card, and gives it away when it is asked.
fn ask_for_card(registers: &Registers) -> Result<()> {
    const TRIES: usize = 10;
    const LOOKS: usize = 15;
    if take_over(registers).is_some() {
        return Ok(());
    }
    registers.set(LINK_POWER, LINK_STAYS_ON);
    sleep_ms(1);
    for _ in 0..TRIES {
        registers.set(CONFIG, ASK_FOR_CARD);
        if (0..LOOKS).any(|_| take_over(registers).is_some()) {
            return Ok(());
        }
        sleep_ms(25);
    }
    Err(Failure::Stuck("let the driver have it"))
}

fn sleeps_deeply(device: Device) -> bool {
    const PCI_EXPRESS: u8 = 0x10;
    const LINK_CONTROL: u8 = 0x10;
    const DEEP_SLEEP: u32 = 1 << 1;
    device.capability(PCI_EXPRESS).is_some_and(|at| device.read(at + LINK_CONTROL) & DEEP_SLEEP != 0)
}

fn turn_on(registers: &Registers, device: Device) -> Result<()> {
    registers.set(LINK_FIXES, NO_LINK_SLEEP_TIMER);
    registers.set(LINK_FIXES, NO_LINK_SLEEP_WAIT);
    registers.set(COPY_LIMIT, MOST_COPY_LIMIT);
    registers.set(CONFIG, WAKES_LINK);
    if sleeps_deeply(device) {
        registers.set(LINK, HAS_LINK_SLEEP);
    } else {
        registers.clear(LINK, HAS_LINK_SLEEP);
    }
    registers.set(POWER, IS_POWERED);
    registers.wait_for(POWER, HAS_CLOCK, HAS_CLOCK, 25).ok_or(Failure::Stuck("get a steady clock"))?;
    registers.keep_awake().ok_or(Failure::Stuck("stay awake"))?;

    // The 7260 loses its place when it wakes without this, and it wants the register read twice around the change.
    let read_twice = || (0..2).for_each(|_| _ = registers.read_internal(OSCILLATOR));
    read_twice();
    registers.set_internal(OSCILLATOR, OSCILLATOR_STAYS_ON);
    read_twice();

    registers.write_internal(CLOCKS_ON, COPY_CLOCK);
    sleep_ms(1);
    registers.set_internal(LINK_STATE, NO_DEEP_LINK_SLEEP);
    registers.write_internal(RADIO_SWITCH_CAUSE, RADIO_WAS_SWITCHED);
    Ok(())
}

pub fn power_up(card: &Card, device: Device) -> Result<()> {
    let registers = card.registers;
    ask_for_card(registers)?;
    registers.write(RESET, RESETS);
    sleep_ms(5);
    turn_on(registers, device)?;
    registers.write(INTERRUPTS, 0);
    if registers.read(POWER) & RADIO_IS_ALLOWED == 0 {
        log!("[wifi] a switch of the machine keeps the radio off");
    }
    Ok(())
}

pub fn power_down(card: &Card) {
    let registers = card.registers;
    registers.write(INTERRUPTS, 0);
    if registers.keep_awake().is_some() {
        registers.write_internal(SCHEDULER_CHANNELS, 0);
        for channel in 0..CHANNELS {
            registers.write(send_config(channel), 0);
            let is_idle = 1 << (16 + channel);
            _ = registers.wait_for(SEND_STATE, is_idle, is_idle, 4);
        }
        _ = ReceiveRing::stop(registers);
        registers.write_internal(CLOCKS_OFF, COPY_CLOCK);
        sleep_ms(1);
    }
    registers.clear(POWER, STAYS_AWAKE);
    registers.set(LINK_POWER, LINK_STAYS_ON);
    registers.set(CONFIG, ASK_FOR_CARD | ENABLES_WAKING);
    sleep_ms(1);
    registers.clear(LINK_POWER, LINK_STAYS_ON);
    sleep_ms(5);
    registers.set(RESET, STOPS_COPYING);
    _ = registers.wait_for(RESET, HAS_STOPPED_COPYING, HAS_STOPPED_COPYING, 1);
    registers.clear(POWER, IS_POWERED);
    registers.write(RESET, RESETS);
    sleep_ms(5);
}

fn configure(card: &mut Card, device: Device, radio: u32) -> Result<()> {
    turn_on(card.registers, device)?;
    let registers = card.registers;
    registers.write_internal(POWER_SOURCE, registers.read_internal(POWER_SOURCE) & !SOURCE_MASK);
    let kind = registers.read(REVISION) & 0xF | (radio & 0x3) << RADIO_KIND_SHIFT;
    let kind = kind | (radio >> 2 & 0x3) << (RADIO_KIND_SHIFT + 4) | (radio >> 4 & 0x3) << (RADIO_KIND_SHIFT + 2);
    registers.write(CONFIG, registers.read(CONFIG) & !(PROCESSOR_KIND | RADIO_KIND) | kind);
    registers.set_internal(POWER_SOURCE, NO_EARLY_POWER_RESET);

    ReceiveRing::stop(registers).ok_or(Failure::Stuck("stop receiving"))?;
    card.receiving.start(registers);
    registers.write(INTERRUPT_DELAY, registers.read(INTERRUPT_DELAY) & !0xFF | USUAL_DELAY | OLD_INTERRUPT_MODE);

    registers.write_internal(SCHEDULER_CHANNELS, 0);
    registers.write(KEEP_WARM, (card.keep_warm.address() >> 4) as u32);
    card.commands.start(registers);
    card.helper.start(registers);
    card.frames.start(registers);
    card.groups.start(registers);
    registers.set_internal(SCHEDULER_CONTROL, STARTS_BY_ITSELF | HAS_31_QUEUES);
    registers.set(SHADOW, SHADOWS_ALL);
    Ok(())
}

fn load_piece(registers: &Registers, piece: &Buffer, address: u32, len: usize) -> Result<()> {
    const ONE_BUFFER: u32 = 1 << 20 | 1 << 12 | 0b11;
    const HIGH_SHIFT: u32 = 28;
    let [from, high_and_len] = load_from(LOAD_CHANNEL);
    registers.write(COPY_CAUSE, HAS_COPIED);
    registers.write(send_config(LOAD_CHANNEL), 0);
    registers.write(LOAD_TO, address);
    registers.write(from, piece.address() as u32);
    registers.write(high_and_len, ((piece.address() >> 32) as u32) << HIGH_SHIFT | len as u32);
    registers.write(send_buffers(LOAD_CHANNEL), ONE_BUFFER);
    registers.write(send_config(LOAD_CHANNEL), SENDS | REPORTS_END);
    poll_copied(registers).ok_or(Failure::Stuck("take its firmware"))
}

fn poll_copied(registers: &Registers) -> Option<()> {
    crate::timer::poll(1000, || (registers.read(COPY_CAUSE) & HAS_COPIED != 0).then_some(()))
}

fn load_section(registers: &Registers, piece: &Buffer, section: Section) -> Result<()> {
    for (index, data) in section.data.chunks(piece.len()).enumerate() {
        piece.copy_from(0, data);
        load_piece(registers, piece, section.address + (index * piece.len()) as u32, data.len())?;
    }
    Ok(())
}

pub fn start(card: &mut Card, device: Device, firmware: &Firmware, image: Image) -> Result<()> {
    const IS_WELL: u16 = 0xCAFE;
    card.forget_events();
    card.registers.write(CAUSE, u32::MAX);
    configure(card, device, firmware.radio)?;
    let registers = card.registers;
    registers.write(CLEAR_DRIVER_STATE, RADIO_IS_OFF);
    registers.write(CLEAR_DRIVER_STATE, COMMANDS_ARE_BLOCKED);
    registers.write(CAUSE, u32::MAX);
    firmware.sections(image).try_for_each(|section| load_section(registers, &card.firmware_piece, section))?;
    registers.write(CAUSE, u32::MAX);
    registers.write(RESET, 0);

    let alive = card.wait_for(1000, |event| event.code == ALIVE)?.ok_or(Failure::Stuck("run its firmware"))?;
    let word = |at: usize| alive.data.get(at..)?.first_chunk().map(|bytes| u32::from_le_bytes(*bytes));
    let (Some(status), Some(errors), Some(scheduler)) = (word(0), word(20), word(40)) else {
        return Err(Failure::Stuck("say how it is"));
    };
    (card.errors, card.scheduler) = (errors, scheduler);
    if status as u16 != IS_WELL {
        return Err(Failure::Stuck("start its firmware well"));
    }
    card.start_commands();
    Ok(())
}
