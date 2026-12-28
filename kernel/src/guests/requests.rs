use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::Ordering::SeqCst;

use guests::controls::event;
use guests::controls::field::*;
use guests::features::Entry;
use guests::segments::Segment;

use super::chip_requests;
use super::chips::MOST_ROUTES;
use super::cpu::{
    Cpu, Event, Events, Inner, NMI_IS_BLOCKED, Waits, control_0, control_4, segment, set_control_0, set_control_4,
    set_long_mode, set_segment,
};
use super::memory::{IS_LOGGED, MOST_REGIONS, Machine, Refused, Region};
use super::registers::{self, LISTED};
use super::run::Failed;
use super::seat::mode;
use super::session::{CR2, Session};
use super::shared_page::PAGES;
use super::support::{Support, support};
use super::{Handle, MOST_CPUS_OF_ONE};
use crate::cpu::{self, fpu};
use crate::linux_calls::errors::*;
use crate::memory::{PAGE, window};
use crate::processes::Process;
use crate::{timer, user};

pub const RUN: u64 = 0xAE80;
const CHECK_EXTENSION: u64 = 0xAE03;

type Answer = Result<c_int, Errno>;

pub enum Made {
    Number(c_int),
    Machine(Arc<Machine>),
    Cpu(Arc<Cpu>),
}

pub fn read<const LEN: usize>(address: u64) -> Result<[u8; LEN], Errno> {
    let mut bytes = [0; LEN];
    user::read(address, &mut bytes).then_some(bytes).ok_or(EFAULT)
}

pub fn write(address: u64, bytes: &[u8]) -> Result<(), Errno> {
    user::write(address, bytes).then_some(()).ok_or(EFAULT)
}

pub fn read_words<const LEN: usize>(address: u64) -> Result<[u64; LEN], Errno> {
    let mut words = [0; LEN];
    user::read_words(address, &mut words).then_some(words).ok_or(EFAULT)
}

fn write_words(address: u64, words: &[u64]) -> Result<(), Errno> {
    user::write_words(address, words).then_some(()).ok_or(EFAULT)
}

pub fn read_number(address: u64) -> Result<u32, Errno> {
    read(address).map(u32::from_le_bytes)
}

fn has_extension(number: u64) -> c_int {
    const USER_MEMORY: u64 = 3;
    const TASK_STATE_ADDRESS: u64 = 4;
    const CPUID: u64 = 7;
    const CHIPS: u64 = 0;
    const HALTS_INSIDE: u64 = 1;
    const USUAL_CPUS: u64 = 9;
    const REGIONS: u64 = 10;
    const RUN_STATE: u64 = 14;
    const REGIONS_CAN_GO: u64 = 21;
    const NMI: u64 = 22;
    const ROUTES: u64 = 25;
    const REGIONS_CAN_JOIN: u64 = 30;
    const TIMER: u64 = 33;
    const FIRST_CPU: u64 = 34;
    const TIMER_STATE: u64 = 35;
    const IDENTITY_MAP_ADDRESS: u64 = 37;
    const EVENTS: u64 = 41;
    const DEBUG_REGISTERS: u64 = 50;
    const XSAVE: u64 = 55;
    const XCRS: u64 = 56;
    const COUNTER_SPEED: u64 = 61;
    const MOST_CPUS: u64 = 66;
    const DEVICE_MESSAGES: u64 = 77;
    const READ_ONLY_MEMORY: u64 = 81;
    const ASKING_A_MACHINE: u64 = 105;
    const LEAVING_AT_ONCE: u64 = 136;
    match number {
        USUAL_CPUS => cpu::count() as c_int,
        MOST_CPUS => MOST_CPUS_OF_ONE as c_int,
        REGIONS => MOST_REGIONS as c_int,
        ROUTES => MOST_ROUTES as c_int,
        USER_MEMORY | TASK_STATE_ADDRESS | CPUID | RUN_STATE | REGIONS_CAN_GO | NMI | REGIONS_CAN_JOIN
        | IDENTITY_MAP_ADDRESS | EVENTS | DEBUG_REGISTERS | XSAVE | XCRS | COUNTER_SPEED | READ_ONLY_MEMORY
        | ASKING_A_MACHINE | LEAVING_AT_ONCE | CHIPS | HALTS_INSIDE | TIMER | FIRST_CPU | TIMER_STATE
        | DEVICE_MESSAGES => 1,
        _ => 0,
    }
}

fn list_registers(address: u64) -> Result<(), Errno> {
    let room = read_number(address)? as usize;
    write(address, &(LISTED.len() as u32).to_le_bytes())?;
    if room < LISTED.len() {
        return Err(E2BIG);
    }
    LISTED.iter().zip((address + 4..).step_by(4)).try_for_each(|(number, at)| write(at, &number.to_le_bytes()))
}

const ENTRY_BYTES: u64 = 40;

fn write_features(address: u64, entries: &[Entry]) -> Result<(), Errno> {
    if (read_number(address)? as usize) < entries.len() {
        return Err(E2BIG);
    }
    write(address, &(entries.len() as u32).to_le_bytes())?;
    for (entry, at) in entries.iter().zip((address + 8..).step_by(ENTRY_BYTES as usize)) {
        let mut bytes = [0; ENTRY_BYTES as usize];
        let [a, b, c, d] = entry.registers;
        for (place, word) in bytes.as_chunks_mut().0.iter_mut().zip([entry.leaf, entry.index, entry.flags, a, b, c, d])
        {
            *place = u32::to_le_bytes(word);
        }
        write(at, &bytes)?;
    }
    Ok(())
}

fn read_features(address: u64) -> Result<Vec<Entry>, Errno> {
    const MOST: u32 = 256;
    let count = read_number(address)?;
    if count > MOST {
        return Err(E2BIG);
    }
    let mut entries = Vec::new();
    entries.try_reserve_exact(count as usize).map_err(|_| ENOMEM)?;
    for at in (address + 8..).step_by(ENTRY_BYTES as usize).take(count as usize) {
        let bytes: [u8; ENTRY_BYTES as usize] = read(at)?;
        let word = |index: usize| u32::from_le_bytes(core::array::from_fn(|byte| bytes[4 * index + byte]));
        let registers = core::array::from_fn(|register| word(3 + register));
        entries.push(Entry { leaf: word(0), index: word(1), flags: word(2), registers });
    }
    Ok(entries)
}

fn ask_system(support: &'static Support, request: u64, argument: u64) -> Result<Made, Errno> {
    const VERSION: u64 = 0xAE00;
    const CREATE_MACHINE: u64 = 0xAE01;
    const LIST_REGISTERS: u64 = 0xC004_AE02;
    const SHARED_BYTES: u64 = 0xAE04;
    const SUPPORTED_FEATURES: u64 = 0xC008_AE05;
    Ok(Made::Number(match request {
        VERSION => 12,
        CREATE_MACHINE if argument != 0 => return Err(EINVAL),
        CREATE_MACHINE => {
            let process = Process::current().ok_or(ESRCH)?;
            return Machine::new(process).map(Made::Machine).ok_or(ENOMEM);
        }
        LIST_REGISTERS => list_registers(argument).map(|()| 0)?,
        CHECK_EXTENSION => has_extension(argument),
        SHARED_BYTES => (PAGES as u64 * PAGE) as c_int,
        SUPPORTED_FEATURES => write_features(argument, &support.features).map(|()| 0)?,
        _ => return Err(EINVAL),
    }))
}

fn set_region(machine: &Machine, address: u64) -> Result<(), Errno> {
    let [first, start, len, place] = read_words(address)?;
    let region = Region { number: first as u32, flags: (first >> 32) as u32, start, len, place };
    machine.set_region(region).map_err(|refused| match refused {
        Refused::IsWrong => EINVAL,
        Refused::Overlaps => EEXIST,
        Refused::NoMemory => ENOMEM,
    })
}

fn write_written(support: &Support, machine: &Machine, address: u64) -> Result<(), Errno> {
    const { assert!(IS_LOGGED == 1) };
    let [number, place] = read_words(address)?;
    let written = machine.take_written(number as u32, support.marks_dirty).ok_or(ENOENT)?;
    write_words(place, &written)
}

fn ask_machine(support: &'static Support, machine: &Arc<Machine>, request: u64, argument: u64) -> Result<Made, Errno> {
    const CREATE_CPU: u64 = 0xAE41;
    const TAKE_WRITTEN: u64 = 0x4010_AE42;
    const SET_REGION: u64 = 0x4020_AE46;
    const SET_TASK_STATE_ADDRESS: u64 = 0xAE47;
    const SET_IDENTITY_MAP_ADDRESS: u64 = 0x4008_AE48;
    Ok(Made::Number(match request {
        CREATE_CPU => {
            let number = u32::try_from(argument).ok().filter(|&number| number < MOST_CPUS_OF_ONE).ok_or(EINVAL)?;
            machine.take_number(number).then_some(()).ok_or(EEXIST)?;
            let cpu = Cpu::new(support, machine.clone(), number);
            if cpu.is_none() {
                machine.give_number_back(number);
            }
            return cpu.map(|cpu| Made::Cpu(Arc::new(cpu))).ok_or(ENOMEM);
        }
        CHECK_EXTENSION => has_extension(argument),
        SET_REGION => set_region(machine, argument).map(|()| 0)?,
        TAKE_WRITTEN => write_written(support, machine, argument).map(|()| 0)?,
        // Only a CPU whose guests cannot start without paging needs memory for these.
        SET_TASK_STATE_ADDRESS | SET_IDENTITY_MAP_ADDRESS => 0,
        _ => return chip_requests::ask(machine, request, argument).map(|()| Made::Number(0)),
    }))
}

const RAX_RBX_RCX_RDX_RSI_RDI_RSP_RBP: [usize; 8] = [0, 3, 1, 2, 6, 7, 4, 5];

fn write_registers(inner: &Inner, session: Session, address: u64) -> Result<(), Errno> {
    let state = inner.state(&session);
    drop(session);
    let mut words = [0; 18];
    RAX_RBX_RCX_RDX_RSI_RDI_RSP_RBP.iter().zip(&mut words).for_each(|(&number, word)| *word = state.registers[number]);
    words[8..16].copy_from_slice(&state.registers[8..]);
    words[16..].copy_from_slice(&[state.rip, state.flags]);
    write_words(address, &words)
}

fn read_registers(cpu: &Cpu, inner: &mut Inner, address: u64) -> Result<(), Errno> {
    let words: [u64; 18] = read_words(address)?;
    let session = inner.session(cpu.support).ok_or(EIO)?;
    let mut state = inner.state(&session);
    RAX_RBX_RCX_RDX_RSI_RDI_RSP_RBP.iter().zip(words).for_each(|(&number, word)| state.registers[number] = word);
    state.registers[8..].copy_from_slice(&words[8..16]);
    [state.rip, state.flags] = [words[16], words[17]];
    inner.events.exception = None;
    inner.set_state(&session, &state);
    inner.note_state(&session);
    Ok(())
}

const CS_DS_ES_FS_GS_SS_TR_LDTR: [usize; 8] = [1, 3, 0, 4, 5, 2, 7, 6];
const SYSTEM_BYTES: usize = 312;
const TABLES_AT: usize = CS_DS_ES_FS_GS_SS_TR_LDTR.len() * Segment::BYTES;
const CONTROLS_AT: usize = TABLES_AT + 32;

fn write_system(inner: &Inner, session: Session, address: u64) -> Result<(), Errno> {
    let mut bytes = [0; SYSTEM_BYTES];
    for (&index, place) in CS_DS_ES_FS_GS_SS_TR_LDTR.iter().zip(bytes.as_chunks_mut::<{ Segment::BYTES }>().0) {
        *place = segment(&session, index).to_bytes();
    }
    for (at, base, limit) in [(0, GUEST_GDTR_BASE, GUEST_GDTR_LIMIT), (16, GUEST_IDTR_BASE, GUEST_IDTR_LIMIT)] {
        let at = TABLES_AT + at;
        bytes[at..at + 8].copy_from_slice(&session.get(base).to_le_bytes());
        bytes[at + 8..at + 10].copy_from_slice(&(session.get(limit) as u16).to_le_bytes());
    }
    let mut waiting = [0; 4];
    if let Some(vector) = inner.events.interrupt {
        waiting[usize::from(vector) / 64] = 1_u64 << (vector % 64);
    }
    let words = [
        control_0(&session),
        inner.registers[CR2],
        session.get(GUEST_CR3),
        control_4(&session),
        inner.priority,
        session.get(GUEST_EFER),
        inner.apic_base,
    ];
    drop(session);
    for (place, word) in bytes[CONTROLS_AT..].as_chunks_mut().0.iter_mut().zip(words.into_iter().chain(waiting)) {
        *place = word.to_le_bytes();
    }
    write(address, &bytes)
}

fn read_system(cpu: &Cpu, inner: &mut Inner, address: u64) -> Result<(), Errno> {
    const POSSIBLE_FEATURES: u64 = 0xD01;
    let bytes: [u8; SYSTEM_BYTES] = read(address)?;
    let word = |at: usize| u64::from_le_bytes(core::array::from_fn(|index| bytes[at + index]));
    let [cr0, cr2, cr3, cr4, priority, features, apic_base, waiting @ ..]: [u64; 11] =
        core::array::from_fn(|index| word(CONTROLS_AT + 8 * index));
    if cr4 & !cpu.support.cr4_possible != 0 || features & !POSSIBLE_FEATURES != 0 || cr0 >> 32 != 0 {
        return Err(EINVAL);
    }
    let session = inner.session(cpu.support).ok_or(EIO)?;
    for (&index, bytes) in CS_DS_ES_FS_GS_SS_TR_LDTR.iter().zip(bytes.as_chunks().0) {
        set_segment(&session, index, &Segment::from_bytes(bytes));
    }
    for (at, base, limit) in [(0, GUEST_GDTR_BASE, GUEST_GDTR_LIMIT), (16, GUEST_IDTR_BASE, GUEST_IDTR_LIMIT)] {
        session.set(base, word(TABLES_AT + at));
        session.set(limit, word(TABLES_AT + at + 8) & 0xFFFF);
    }
    session.set(GUEST_CR3, cr3);
    set_control_4(&session, cr4);
    set_control_0(&session, cr0);
    set_long_mode(&session, features);
    inner.registers[CR2] = cr2;
    (inner.priority, inner.apic_base, inner.forgets_addresses) = (priority & 0xF, apic_base, true);
    let first = waiting.iter().zip(0_u8..).find(|(word, _)| **word != 0);
    inner.events.interrupt = first.map(|(word, index)| 64 * index + word.trailing_zeros() as u8);
    inner.note_state(&session);
    drop(session);
    inner.load_pointers(cpu.support, &cpu.machine).ok_or(EINVAL)
}

fn exchange_registers(cpu: &Cpu, inner: &mut Inner, address: u64, is_write: bool) -> Answer {
    const MOST: u32 = 256;
    let count = read_number(address)?;
    if count > MOST {
        return Err(E2BIG);
    }
    for (done, at) in (address + 8..).step_by(16).take(count as usize).enumerate() {
        let [number, value] = read_words(at)?;
        let session = inner.session(cpu.support).ok_or(EIO)?;
        let found = if is_write {
            registers::set(inner, &session, &cpu.machine, number as u32, value).map(|()| value)
        } else {
            registers::get(inner, &session, number as u32)
        };
        drop(session);
        let Some(value) = found else { return Ok(done as c_int) };
        if !is_write {
            write_words(at + 8, &[value])?;
        }
    }
    Ok(count as c_int)
}

const STATE_BYTES: usize = PAGE as usize;

/// The CPU faults when it restores a state with bits that it does not know.
fn is_state_right(bytes: &[u8; STATE_BYTES], possible: u64) -> bool {
    const CONTROL: usize = 24;
    const HEADER: usize = 512;
    const PARTS_END: usize = HEADER + 8;
    const HEADER_END: usize = HEADER + 64;
    let control = u32::from_le_bytes(core::array::from_fn(|at| bytes[CONTROL + at]));
    let parts = u64::from_le_bytes(core::array::from_fn(|at| bytes[HEADER + at]));
    control >> 16 == 0 && parts & !possible == 0 && bytes[PARTS_END..HEADER_END].iter().all(|&byte| byte == 0)
}

fn state_page(inner: &Inner) -> *mut [u8; STATE_BYTES] {
    window(inner.float_state.address())
}

fn write_state(inner: &Inner, address: u64) -> Result<(), Errno> {
    // SAFETY: the page belongs to this virtual CPU, which is locked.
    write(address, unsafe { &*state_page(inner) })
}

fn read_state(cpu: &Cpu, inner: &mut Inner, address: u64) -> Result<(), Errno> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(STATE_BYTES).map_err(|_| ENOMEM)?;
    bytes.resize(STATE_BYTES, 0);
    user::read(address, &mut bytes).then_some(()).ok_or(EFAULT)?;
    let bytes = bytes.first_chunk().ok_or(EINVAL)?;
    is_state_right(bytes, cpu.support.parts_of_state()).then_some(()).ok_or(EINVAL)?;
    // SAFETY: as above.
    unsafe { state_page(inner).write(*bytes) };
    Ok(())
}

const LEGACY_AND_PARTS: usize = 520;

fn write_legacy_state(inner: &Inner, address: u64) -> Result<(), Errno> {
    // SAFETY: as above.
    let state = unsafe { &*state_page(inner) };
    let mut bytes = [0; 416];
    bytes[..128].copy_from_slice(&state[32..160]);
    bytes[128..133].copy_from_slice(&state[..5]);
    bytes[134..136].copy_from_slice(&state[6..8]);
    bytes[136..152].copy_from_slice(&state[8..24]);
    bytes[152..408].copy_from_slice(&state[160..416]);
    bytes[408..412].copy_from_slice(&state[24..28]);
    write(address, &bytes)
}

fn read_legacy_state(inner: &mut Inner, address: u64) -> Result<(), Errno> {
    const X87_AND_SSE: u8 = 3;
    let bytes: [u8; 416] = read(address)?;
    // SAFETY: as above.
    let state = unsafe { &mut *state_page(inner) };
    state[32..160].copy_from_slice(&bytes[..128]);
    state[..5].copy_from_slice(&bytes[128..133]);
    state[6..8].copy_from_slice(&bytes[134..136]);
    state[8..24].copy_from_slice(&bytes[136..152]);
    state[160..416].copy_from_slice(&bytes[152..408]);
    state[24..26].copy_from_slice(&bytes[408..410]);
    state[LEGACY_AND_PARTS - 8] |= X87_AND_SSE;
    Ok(())
}

fn write_choice(inner: &Inner, address: u64) -> Result<(), Errno> {
    let mut words = [0; 49];
    (words[0], words[2]) = (1, inner.state);
    write_words(address, &words)
}

fn read_choice(cpu: &Cpu, inner: &mut Inner, address: u64) -> Result<(), Errno> {
    let words: [u64; 49] = read_words(address)?;
    let count = (words[0] as u32 as usize).min(16);
    for [number, value] in words[1..=2 * count].as_chunks().0 {
        let is_right = *number as u32 == 0 && guests::features::is_state_possible(*value, cpu.support.parts_of_state());
        is_right.then_some(()).ok_or(EINVAL)?;
        inner.state = *value;
    }
    Ok(())
}

fn write_events(inner: &Inner, session: Session, address: u64) -> Result<(), Errno> {
    let blocked = session.get(GUEST_INTERRUPTIBILITY);
    drop(session);
    let mut bytes = [0; 64];
    let sent = inner.events.sent;
    let is_kind = |kind: u32| sent.is_some_and(|sent| sent.information & event::KIND == kind);
    let sent_vector = sent.map_or(0, |sent| sent.information as u8);
    if let Some((vector, error)) = inner.events.exception {
        bytes[..3].copy_from_slice(&[1, vector, error.is_some().into()]);
        bytes[4..8].copy_from_slice(&error.unwrap_or(0).to_le_bytes());
    } else if let Some(sent) = sent.filter(|_| is_kind(event::EXCEPTION)) {
        bytes[..3].copy_from_slice(&[1, sent_vector, (sent.information & event::HAS_ERROR != 0).into()]);
        bytes[4..8].copy_from_slice(&sent.error.to_le_bytes());
    }
    if let Some(vector) = inner.events.interrupt.or(is_kind(event::EXTERNAL).then_some(sent_vector)) {
        bytes[8..10].copy_from_slice(&[1, vector]);
    }
    bytes[11] = blocked as u8 & 3;
    bytes[12] = is_kind(event::NMI).into();
    bytes[13] = inner.events.has_nmi.into();
    bytes[14] = (blocked & NMI_IS_BLOCKED != 0).into();
    write(address, &bytes)
}

fn read_events(cpu: &Cpu, inner: &mut Inner, address: u64) -> Result<(), Errno> {
    const HAS_NMI: u32 = 1;
    const HAS_BLOCKING: u32 = 4;
    let bytes: [u8; 64] = read(address)?;
    let flags = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let error = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let session = inner.session(cpu.support).ok_or(EIO)?;
    let nmi = Event { information: event::IS_VALID | event::NMI | 2, error: 0, len: 0 };
    inner.events = Events {
        sent: (bytes[12] != 0).then_some(nmi),
        exception: (bytes[0] != 0).then_some((bytes[1], (bytes[2] != 0).then_some(error))),
        interrupt: (bytes[8] != 0).then_some(bytes[9]),
        has_nmi: if flags & HAS_NMI != 0 { bytes[13] != 0 } else { inner.events.has_nmi },
    };
    let blocked = session.get(GUEST_INTERRUPTIBILITY);
    let blocked = if flags & HAS_BLOCKING != 0 { blocked & !3 | u64::from(bytes[11] & 3) } else { blocked };
    let nmi_blocked = if bytes[14] != 0 { NMI_IS_BLOCKED } else { 0 };
    session.set(GUEST_INTERRUPTIBILITY, blocked & !NMI_IS_BLOCKED | nmi_blocked);
    inner.note_state(&session);
    Ok(())
}

fn write_debug(inner: &Inner, session: Session, address: u64) -> Result<(), Errno> {
    let control = session.get(GUEST_DR7);
    drop(session);
    let mut words = [0; 16];
    words[..4].copy_from_slice(&inner.debug);
    (words[4], words[5]) = (inner.debug_status, control);
    write_words(address, &words)
}

fn read_debug(cpu: &Cpu, inner: &mut Inner, address: u64) -> Result<(), Errno> {
    let [a, b, c, d, status, control]: [u64; 6] = read_words(address)?;
    if status >> 32 != 0 || control >> 32 != 0 {
        return Err(EINVAL);
    }
    let session = inner.session(cpu.support).ok_or(EIO)?;
    session.set(GUEST_DR7, control);
    drop(session);
    (inner.debug, inner.debug_status) = ([a, b, c, d], status);
    Ok(())
}

fn run(cpu: &Cpu) -> Answer {
    cpu.run().map(|()| 0).map_err(|failed| match failed {
        Failed::IsInterrupted => EINTR,
        Failed::HasNoUnit => EIO,
    })
}

fn interrupt(inner: &mut Inner, vector: u32) -> Result<(), Errno> {
    let vector = u8::try_from(vector).map_err(|_| EINVAL)?;
    if inner.events.interrupt.is_some() {
        return Err(EEXIST);
    }
    inner.events.interrupt = Some(vector);
    Ok(())
}

fn set_run_state(cpu: &Cpu, inner: &mut Inner, state: u32) -> Result<(), Errno> {
    const LAST: u8 = mode::HALTED;
    let state = u8::try_from(state).ok().filter(|&state| state <= LAST).ok_or(EINVAL)?;
    if state != mode::RUNS && !cpu.has_chips {
        return Err(EINVAL);
    }
    cpu.seat.take_reset();
    cpu.seat.take_start();
    cpu.seat.mode.store(state, SeqCst);
    inner.waits = Waits::Nothing;
    Ok(())
}

fn ask_cpu(cpu: &Cpu, request: u64, argument: u64) -> Answer {
    const GET_REGISTERS: u64 = 0x8090_AE81;
    const SET_REGISTERS: u64 = 0x4090_AE82;
    const GET_SYSTEM: u64 = 0x8138_AE83;
    const SET_SYSTEM: u64 = 0x4138_AE84;
    const INTERRUPT: u64 = 0x4004_AE86;
    const GET_NUMBERED: u64 = 0xC008_AE88;
    const SET_NUMBERED: u64 = 0x4008_AE89;
    const GET_LEGACY_STATE: u64 = 0x81A0_AE8C;
    const SET_LEGACY_STATE: u64 = 0x41A0_AE8D;
    const SET_FEATURES: u64 = 0x4008_AE90;
    const GET_FEATURES: u64 = 0xC008_AE91;
    const GET_APIC: u64 = 0x8400_AE8E;
    const SET_APIC: u64 = 0x4400_AE8F;
    const SET_PRIORITY_PLACE: u64 = 0x4008_AE93;
    const GET_RUN_STATE: u64 = 0x8004_AE98;
    const SET_RUN_STATE: u64 = 0x4004_AE99;
    const NMI: u64 = 0xAE9A;
    const GET_EVENTS: u64 = 0x8040_AE9F;
    const SET_EVENTS: u64 = 0x4040_AEA0;
    const GET_DEBUG: u64 = 0x8080_AEA1;
    const SET_DEBUG: u64 = 0x4080_AEA2;
    const GET_COUNTER_SPEED: u64 = 0xAEA3;
    const GET_STATE: u64 = 0x9000_AEA4;
    const SET_STATE: u64 = 0x5000_AEA5;
    const GET_CHOICE: u64 = 0x8188_AEA6;
    const SET_CHOICE: u64 = 0x4188_AEA7;
    if request == RUN {
        return if argument == 0 { run(cpu) } else { Err(EINVAL) };
    }
    let mut inner = cpu.inner.lock();
    let inner = &mut *inner;
    let session = |inner: &Inner| inner.session(cpu.support).ok_or(EIO);
    match request {
        GET_REGISTERS => write_registers(inner, session(inner)?, argument)?,
        SET_REGISTERS => read_registers(cpu, inner, argument)?,
        GET_SYSTEM => write_system(inner, session(inner)?, argument)?,
        SET_SYSTEM => read_system(cpu, inner, argument)?,
        INTERRUPT if cpu.has_chips => return Err(ENXIO),
        INTERRUPT => interrupt(inner, read_number(argument)?)?,
        // A guest without a place for its priority in memory uses the register, and there is no other way here.
        SET_PRIORITY_PLACE if read_words(argument)? == [0] => {}
        GET_APIC | SET_APIC if !cpu.has_chips => return Err(EINVAL),
        GET_APIC => {
            let bytes = cpu.seat.apic.lock().to_bytes(timer::ns());
            write(argument, &bytes)?;
        }
        SET_APIC => {
            let bytes = read(argument)?;
            cpu.seat.apic.lock().load(&bytes, timer::ns());
        }
        GET_NUMBERED | SET_NUMBERED => return exchange_registers(cpu, inner, argument, request == SET_NUMBERED),
        GET_LEGACY_STATE => write_legacy_state(inner, argument)?,
        SET_LEGACY_STATE => read_legacy_state(inner, argument)?,
        SET_FEATURES => inner.features = read_features(argument)?,
        GET_FEATURES => write_features(argument, &inner.features)?,
        GET_RUN_STATE => write(argument, &u32::from(cpu.seat.mode.load(SeqCst)).to_le_bytes())?,
        SET_RUN_STATE => set_run_state(cpu, inner, read_number(argument)?)?,
        NMI => inner.events.has_nmi = true,
        GET_EVENTS => write_events(inner, session(inner)?, argument)?,
        SET_EVENTS => read_events(cpu, inner, argument)?,
        GET_DEBUG => write_debug(inner, session(inner)?, argument)?,
        SET_DEBUG => read_debug(cpu, inner, argument)?,
        GET_COUNTER_SPEED => return Ok(timer::cycles_per_ms() as c_int),
        GET_STATE => write_state(inner, argument)?,
        SET_STATE => read_state(cpu, inner, argument)?,
        GET_CHOICE => write_choice(inner, argument)?,
        SET_CHOICE => read_choice(cpu, inner, argument)?,
        _ => return Err(EINVAL),
    }
    Ok(0)
}

/// A machine reads and writes the memory of the program that made it, so no other one can use it.
pub fn control(handle: &Handle, request: u64, argument: u64) -> Result<Made, Errno> {
    let support = support().ok_or(ENODEV)?;
    let is_own = |machine: &Machine| Process::current().is_some_and(|process| machine.belongs_to(process));
    match handle {
        Handle::System => ask_system(support, request, argument),
        Handle::Machine(machine) if is_own(machine) => ask_machine(support, machine, request, argument),
        Handle::Cpu(cpu) if is_own(&cpu.machine) => ask_cpu(cpu, request, argument).map(Made::Number),
        Handle::Machine(_) | Handle::Cpu(_) => Err(EIO),
    }
}

const _: () = assert!(STATE_BYTES >= fpu::MOST_STATE);
