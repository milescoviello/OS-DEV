use alloc::vec::Vec;

use super::deliver::USES_OTHER_STACK;
use super::frame::{self, CONTEXT, CONTEXT_WORDS, Context, Details, Fault, Frame, INFO, Stack};
use super::{DEFAULT, NEVER_BLOCKED, Signal, action_of, with};
use crate::cpu::Registers;
use crate::cpu::fpu;
use crate::cpu::segments::{USER_CODE, USER_DATA};
use crate::log;
use crate::processes::Process;
use crate::task::{Interrupted, Task, float_state};
use crate::user;

const BAD_CALL: Signal = Signal(31);
const RED_ZONE: u64 = 128;
const STARTS_CALLS_AGAIN: u32 = 1 << 28;
const LETS_ITSELF_IN: u32 = 1 << 30;
const ACTS_ONCE: u32 = 1 << 31;
const STOPS_OF_THE_CPU: u64 = 1 << 8 | 1 << 10 | 1 << 16;
const END_OF_USER_MEMORY: u64 = 1 << 47;

const SMALL_STATE: usize = 512;
const SMALLEST_WHOLE_STATE: u32 = 576;
const NOTE: usize = 464;
const NOTE_WORDS: usize = 12;
const STARTS_WHOLE_STATE: u32 = 0x4650_5853;
const ENDS_WHOLE_STATE: u32 = 0x4650_5845;

struct Note([u32; NOTE_WORDS]);

impl Note {
    /// It lies in the part of the state that the CPU leaves to programs.
    fn of(size: u32) -> Self {
        let mut words = [0; NOTE_WORDS];
        if float_state::is_whole() {
            let state = fpu::enabled_state();
            words[..5].copy_from_slice(&[STARTS_WHOLE_STATE, size + 4, state as u32, (state >> 32) as u32, size]);
        }
        Self(words)
    }

    fn bytes(&self) -> [u8; NOTE_WORDS * 4] {
        let mut bytes = [0; NOTE_WORDS * 4];
        bytes.as_chunks_mut().0.iter_mut().zip(self.0).for_each(|(bytes, word)| *bytes = word.to_le_bytes());
        bytes
    }
}

fn write_float_state(address: u64) -> Option<()> {
    let state = float_state::snapshot()?;
    let end = address + state.len() as u64;
    let is_written = user::write(address, &state[..NOTE])
        && user::write(address + NOTE as u64, &Note::of(state.len() as u32).bytes())
        && user::write(address + SMALL_STATE as u64, &state[SMALL_STATE..])
        && (!float_state::is_whole() || user::write(end, &ENDS_WHOLE_STATE.to_le_bytes()));
    is_written.then_some(())
}

fn take_fault(task: &mut Task, signal: Signal) -> Option<Fault> {
    if task.lx_fault_valid == 0 || task.lx_fault_signo != signal.number() {
        return None;
    }
    task.lx_fault_valid = 0;
    Some(Fault { error: task.lx_fault_err, vector: task.lx_fault_trapno, page_address: task.lx_fault_cr2 })
}

fn start_again(now: &mut Registers, call: usize) {
    const INSTRUCTION_LEN: u64 = 2;
    (now.rip, now.rax) = (now.rip.wrapping_sub(INSTRUCTION_LEN), call as u64);
}

/// Without a handler the program must not notice that something interrupted its call.
pub fn start_call_again(task: &mut Task, now: &mut Registers) {
    if let Some(Interrupted { call, .. }) = task.interrupted_call.take() {
        start_again(now, call);
    }
}

pub fn enter(process: Process, task: &mut Task, now: &mut Registers, signal: Signal) -> Option<()> {
    let action = action_of(process, signal);
    let restorer = with(process, |signals| signals.restorer);
    if !action.is_handled() || restorer == 0 {
        return None;
    }
    let fault = take_fault(task, signal);
    if fault.is_some() && signal.is_in(task.sig_blocked) {
        return None;
    }
    let (start, size) = (task.sig_alt_base, task.sig_alt_size);
    let is_in_use = size != 0 && now.rsp > start && now.rsp <= start + size;
    let goes_there = action.flags & USES_OTHER_STACK != 0 && size != 0 && !is_in_use;
    let top = if goes_there { start + size } else { now.rsp.wrapping_sub(RED_ZONE) };
    let is_whole = float_state::is_whole();
    let room = float_state::size() as u64 + if is_whole { 4 } else { 0 };
    let float_state = top.wrapping_sub(room) & !63;
    let address = (float_state.wrapping_sub(frame::SIZE) & !15).wrapping_sub(8);
    if !user::prepare_write(address, (float_state + room).wrapping_sub(address)) {
        return None;
    }
    let interrupted = task.interrupted_call.take().filter(|interrupted| interrupted.goes_on_after_handler);
    if let Some(Interrupted { call, .. }) = interrupted.filter(|_| action.flags & STARTS_CALLS_AGAIN != 0) {
        start_again(now, call);
    }
    let (code, details) = match &fault {
        Some(_) if signal == BAD_CALL => {
            let (address, number) = (task.lx_fault_addr, task.lx_fault_number);
            (task.lx_fault_code, Details::Call { address, call: now.rax as u32, number })
        }
        Some(_) => (task.lx_fault_code, Details::Fault { address: task.lx_fault_addr }),
        None => (task.sig_q_code, Details::Sender { who: task.sig_q_who, value: task.sig_q_value }),
    };
    let mask = if task.lx_frame_mask_set != 0 { task.lx_frame_mask } else { task.sig_blocked }.rotate_right(1);
    let frame = Frame {
        returns_to: restorer,
        registers: now,
        stack: Stack { start, size, is_in_use },
        fault,
        mask,
        float_state,
        has_whole_float_state: is_whole,
        signal: signal.0,
        code,
        details,
    };
    write_float_state(float_state)?;
    if !user::write_words(address, &frame.words()) {
        return None;
    }
    (now.rsp, now.rip, now.rax) = (address, action.handler, 0);
    (now.rdi, now.rsi, now.rdx) = (signal.0.into(), address + INFO, address + CONTEXT);
    now.rflags &= !STOPS_OF_THE_CPU;
    let own = if action.flags & LETS_ITSELF_IN != 0 { 0 } else { signal.bit() };
    task.sig_blocked = (task.sig_blocked | action.blocks | own) & !NEVER_BLOCKED;
    if action.flags & ACTS_ONCE != 0 {
        with(process, |signals| signals.action(signal).handler = DEFAULT.handler);
    }
    (task.sig_in, task.has_entered_handler) = (0, true);
    Some(())
}

fn whole_state_size(address: u64) -> Option<usize> {
    let mut note = [0; NOTE_WORDS * 4];
    if !float_state::is_whole() || !user::read(address + NOTE as u64, &mut note) {
        return None;
    }
    let word = |index: usize| note[index * 4..].first_chunk().map_or(0, |bytes| u32::from_le_bytes(*bytes));
    let size = word(4);
    let fits = (SMALLEST_WHOLE_STATE..=float_state::size() as u32).contains(&size) && size <= word(1);
    let mut end = [0; 4];
    (word(0) == STARTS_WHOLE_STATE
        && fits
        && user::read(address + u64::from(size), &mut end)
        && u32::from_le_bytes(end) == ENDS_WHOLE_STATE)
        .then_some(size as usize)
}

fn load_float_state(address: u64) -> Option<()> {
    if address == 0 {
        float_state::install_own(None, false);
        return Some(());
    }
    let whole = whole_state_size(address);
    let size = whole.unwrap_or(SMALL_STATE);
    let mut state = Vec::new();
    state.try_reserve_exact(size).ok()?;
    state.resize(size, 0);
    if !user::read(address, &mut state) {
        return None;
    }
    float_state::install_own(Some(&state), whole.is_none());
    Some(())
}

fn restore(task: &mut Task, now: &mut Registers) -> Option<()> {
    let mut words = [0; CONTEXT_WORDS];
    if !user::read_words(now.rsp, &mut words) {
        return None;
    }
    let context = Context::read(&words);
    if context.instruction() >= END_OF_USER_MEMORY || context.stack_pointer() >= END_OF_USER_MEMORY {
        return None;
    }
    load_float_state(context.float_state)?;
    context.put_into(now);
    (now.cs, now.ss) = (USER_CODE.into(), USER_DATA.into());
    task.sig_blocked = context.mask.rotate_left(1) & !NEVER_BLOCKED;
    task.sig_in = 0;
    Some(())
}

pub fn leave(task: &mut Task, now: &mut Registers) {
    const ENDED_BY_BAD_ACCESS: i32 = 128 + 11;
    let frame = now.rsp;
    if restore(task, now).is_none() {
        log!(
            "[signal] pid {} tid {}: rt_sigreturn with an unusable frame at {frame:x} -- killing it, as Linux would",
            Process::current().map_or(0, Process::id),
            task.id
        );
        if let Some(process) = Process::current() {
            process.exit(ENDED_BY_BAD_ACCESS);
        }
    }
}
