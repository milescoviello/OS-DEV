use alloc::vec::Vec;
use core::ffi::c_int;

use super::{Part, Tracee};
use crate::cpu::Registers;
use crate::cpu::fpu;
use crate::task::thread_pointer::is_allowed;
use crate::task::watchpoints::Watchpoints;
use crate::task::{Interrupted, float_state};

pub const REGISTERS: usize = 27;
pub type Details = [u8; 128];

const STEP: u64 = 1 << 8;
const CHANGEABLE_FLAGS: u64 = 0x0CD5;
const ALWAYS_SET: u64 = 0x202;
const END_OF_PROGRAMS: u64 = 1 << 47;
const NO_CALL: u64 = u64::MAX;
/// Debuggers tell a program with 64 bits from one with 32 by this number.
const CODE_ON_LINUX: u64 = 0x33;
const DATA_ON_LINUX: u64 = 0x2B;
const SMALL_STATE: usize = 512;
const ENABLED_PARTS: usize = 464;

pub fn details_of(signal: c_int, code: c_int, fields: [u64; 2]) -> Details {
    let mut details = [0; 128];
    details[0..4].copy_from_slice(&signal.to_le_bytes());
    details[8..12].copy_from_slice(&code.to_le_bytes());
    details[16..24].copy_from_slice(&fields[0].to_le_bytes());
    details[24..32].copy_from_slice(&fields[1].to_le_bytes());
    details
}

impl Tracee {
    fn frame(&mut self) -> Option<&mut Registers> {
        // SAFETY: the thread is stopped, and its registers are on its own kernel stack until it goes on.
        unsafe { self.registers.as_mut() }
    }

    fn interrupted_call(&mut self) -> Option<&mut Option<Interrupted>> {
        // SAFETY: as above, only the thread itself uses the field.
        unsafe { self.task.as_mut() }.map(|task| &mut task.interrupted_call)
    }

    fn call_number(&mut self) -> u64 {
        let interrupted = self.interrupted_call().and_then(|interrupted| *interrupted);
        self.call.or(interrupted.map(|interrupted| interrupted.call as u64)).unwrap_or(NO_CALL)
    }

    pub fn registers(&mut self) -> Option<[u64; REGISTERS]> {
        let call = self.call_number();
        let now = Registers { ..*self.frame()? };
        // SAFETY: a stopped thread keeps its task.
        let task = unsafe { &*self.task };
        Some([
            now.r15,
            now.r14,
            now.r13,
            now.r12,
            now.rbp,
            now.rbx,
            now.r11,
            now.r10,
            now.r9,
            now.r8,
            now.rax,
            now.rcx,
            now.rdx,
            now.rsi,
            now.rdi,
            call,
            now.rip,
            CODE_ON_LINUX,
            now.rflags & !STEP,
            now.rsp,
            DATA_ON_LINUX,
            task.fs_base,
            task.gs_base,
            0,
            0,
            0,
            0,
        ])
    }

    pub fn set_registers(&mut self, words: &[u64; REGISTERS]) -> Option<()> {
        let [r15, r14, r13, r12, rbp, rbx, r11, r10, r9, r8, rax, rcx, rdx, rsi, rdi, call, rest @ ..] = *words;
        let [rip, _, rflags, rsp, _, fs_base, gs_base, ..] = rest;
        let is_possible = rip < END_OF_PROGRAMS && rsp < END_OF_PROGRAMS && is_allowed(fs_base) && is_allowed(gs_base);
        is_possible.then_some(())?;
        let now = self.frame()?;
        let rflags = rflags & CHANGEABLE_FLAGS | ALWAYS_SET;
        let Registers { int_no, err_code, cs, ss, .. } = *now;
        *now = Registers {
            r15,
            r14,
            r13,
            r12,
            r11,
            r10,
            r9,
            r8,
            rbp,
            rdi,
            rsi,
            rdx,
            rcx,
            rbx,
            rax,
            int_no,
            err_code,
            rip,
            cs,
            rflags,
            rsp,
            ss,
        };
        // SAFETY: a stopped thread keeps its task, which loads these when it goes on.
        let task = unsafe { &mut *self.task };
        (task.fs_base, task.gs_base) = (fs_base, gs_base);
        if self.part() == Part::BeforeCall {
            self.call = Some(call);
        } else if call == NO_CALL {
            self.call = None;
            task.interrupted_call = None;
        }
        Some(())
    }

    pub fn float_state(&self, is_whole: bool) -> Option<Vec<u8>> {
        // SAFETY: a stopped thread keeps its task, and is off its CPU.
        let state = float_state::of_stopped(unsafe { &*self.task })?;
        let len = if is_whole { state.len() } else { SMALL_STATE };
        let mut copy = Vec::new();
        copy.try_reserve_exact(len).ok()?;
        copy.extend_from_slice(&state[..len]);
        if is_whole {
            copy[ENABLED_PARTS..][..8].copy_from_slice(&fpu::enabled_state().to_le_bytes());
        }
        Some(copy)
    }

    pub fn set_float_state(&mut self, state: &[u8]) {
        // SAFETY: as above.
        float_state::change_stopped(unsafe { &*self.task }, state);
    }

    pub fn watchpoints(&mut self) -> &mut Watchpoints {
        // SAFETY: as above. The thread loads them when it goes on.
        unsafe { &mut (*self.task).watchpoints }
    }

    pub fn mask(&self) -> u64 {
        // SAFETY: as above.
        unsafe { (*self.task).sig_blocked }
    }

    pub fn set_mask(&mut self, mask: u64) {
        // SAFETY: as above.
        unsafe { (*self.task).sig_blocked = mask };
    }
}
