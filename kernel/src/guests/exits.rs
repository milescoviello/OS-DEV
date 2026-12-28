use core::sync::atomic::Ordering::SeqCst;

use guests::controls::field::*;
use guests::controls::{event, reason};
use guests::features;

use super::cpu::{
    Cpu, INTERRUPTS_ON, Inner, LONG_MODE, LONG_MODE_ACTIVE, PAGING, RSP, UNDEFINED, Waits, control_0, control_4,
    set_control_0, set_control_4, set_long_mode,
};
use super::registers;
use super::seat::mode;
use super::session::Session;
use super::shared_page::{Leaving, MOST_AT_ONCE};
use crate::log;
use crate::memory::PAGE;

const RAX: usize = 0;
const RCX: usize = 1;
const RDX: usize = 2;
const RBX: usize = 3;
const RSI: usize = 6;
const RDI: usize = 7;

const PROTECTED: u64 = 1 << 0;
const NOT_WRITE_THROUGH: u64 = 1 << 29;
const CACHE_DISABLED: u64 = 1 << 30;
const EXTENSION: u64 = 1 << 4;
const LONG_ENTRIES: u64 = 1 << 5;

pub enum Next {
    Enter,
    LookOutside,
    Access { address: u64, is_write: bool, is_walk: bool },
    LoadPointers,
    WriteStrings { bytes: usize, port: u16, count: usize, address: u64, address_bytes: usize },
    Leave(Leaving),
}

fn halves(value: u64) -> (u64, u64) {
    (value & 0xFFFF_FFFF, value >> 32)
}

fn register(inner: &Inner, session: &Session, number: usize) -> u64 {
    if number == RSP { session.get(GUEST_RSP) } else { inner.registers[number] }
}

fn set_register(inner: &mut Inner, session: &Session, number: usize, value: u64) {
    if number == RSP {
        session.set(GUEST_RSP, value);
    } else {
        inner.registers[number] = value;
    }
}

pub fn change_control_0(session: &Session, value: u64) -> Option<()> {
    let is_right = value >> 32 == 0
        && (value & PAGING == 0 || value & PROTECTED != 0)
        && (value & NOT_WRITE_THROUGH == 0 || value & CACHE_DISABLED != 0);
    is_right.then_some(())?;
    let features = session.get(GUEST_EFER);
    if (control_0(session) ^ value) & PAGING != 0 && features & LONG_MODE != 0 {
        if value & PAGING != 0 {
            (control_4(session) & LONG_ENTRIES != 0).then_some(())?;
            set_long_mode(session, features | LONG_MODE_ACTIVE);
        } else {
            set_long_mode(session, features & !LONG_MODE_ACTIVE);
        }
    }
    set_control_0(session, value | EXTENSION);
    Some(())
}

pub fn change_control_4(session: &Session, value: u64, possible: u64) -> Option<()> {
    let is_long = session.get(GUEST_EFER) & LONG_MODE_ACTIVE != 0;
    (value & !possible == 0 && (!is_long || value & LONG_ENTRIES != 0)).then_some(())?;
    set_control_4(session, value);
    Some(())
}

impl Cpu {
    fn on_control_register(&self, inner: &mut Inner, session: &Session) -> Next {
        const MOVE_TO: u64 = 0;
        const MOVE_FROM: u64 = 1;
        const CLEAR_SWITCHED: u64 = 2;
        const SWITCHED: u64 = 1 << 3;
        let qualification = session.get(EXIT_QUALIFICATION);
        let general = (qualification >> 8 & 0xF) as usize;
        let value = register(inner, session, general);
        let (which, kind) = (qualification & 0xF, qualification >> 4 & 3);
        let changed = match (which, kind) {
            (0, MOVE_TO) => change_control_0(session, value),
            (0, CLEAR_SWITCHED) => {
                set_control_0(session, control_0(session) & !SWITCHED);
                Some(())
            }
            (0, _) => {
                const LOADED: u64 = 0xF;
                let now = control_0(session);
                let loaded = qualification >> 16 & LOADED | now & PROTECTED;
                change_control_0(session, now & !LOADED | loaded)
            }
            (4, MOVE_TO) => change_control_4(session, value, self.support.cr4_possible),
            (8, MOVE_TO) if value <= 0xF && self.has_chips => {
                self.seat.apic.lock().set_task_priority((value as u8) << 4);
                inner.skip(session);
                return Next::Enter;
            }
            (8, MOVE_TO) if value <= 0xF => {
                let lets_more_through = value < inner.priority;
                inner.priority = value;
                inner.skip(session);
                return if lets_more_through { Next::Leave(Leaving::PriorityChanged) } else { Next::Enter };
            }
            (8, MOVE_FROM) => {
                let priority =
                    if self.has_chips { u64::from(self.seat.apic.lock().task_priority() >> 4) } else { inner.priority };
                set_register(inner, session, general, priority);
                inner.skip(session);
                return Next::Enter;
            }
            _ => None,
        };
        if changed.is_none() {
            inner.refuse();
            return Next::Enter;
        }
        inner.skip(session);
        inner.forgets_addresses = true;
        Next::LoadPointers
    }

    fn on_debug_register(&self, inner: &mut Inner, session: &Session) -> Next {
        const EXTENSIONS: u64 = 1 << 3;
        const ALWAYS_IN_STATUS: u64 = 0xFFFF_0FF0;
        const ALWAYS_IN_CONTROL: u64 = 1 << 10;
        let qualification = session.get(EXIT_QUALIFICATION);
        let (which, is_from) = ((qualification & 7) as usize, qualification >> 4 & 1 != 0);
        let general = (qualification >> 8 & 0xF) as usize;
        if matches!(which, 4 | 5) && control_4(session) & EXTENSIONS != 0 {
            inner.events.exception = Some((UNDEFINED, None));
            return Next::Enter;
        }
        let value = register(inner, session, general);
        match which {
            0..=3 if is_from => set_register(inner, session, general, inner.debug[which]),
            0..=3 => inner.debug[which] = value,
            4 | 6 if is_from => set_register(inner, session, general, session.debug_status()),
            _ if is_from => set_register(inner, session, general, session.get(GUEST_DR7)),
            _ if value >> 32 != 0 => {
                inner.refuse();
                return Next::Enter;
            }
            4 | 6 => session.set_debug_status(value & 0xE00F | ALWAYS_IN_STATUS),
            _ => session.set(GUEST_DR7, value & 0xFFFF_2FFF | ALWAYS_IN_CONTROL),
        }
        inner.skip(session);
        Next::LookOutside
    }

    fn on_cpuid(&self, inner: &mut Inner, session: &Session) {
        const XSAVE_IS_ON: u64 = 1 << 18;
        let [leaf, index] = [RAX, RCX].map(|number| inner.registers[number] as u32);
        let has_xsave = control_4(session) & XSAVE_IS_ON != 0;
        let bytes = features::state_bytes(&inner.features, inner.state);
        let answer = features::answer(&inner.features, leaf, index, has_xsave, bytes);
        for (number, value) in [RAX, RBX, RCX, RDX].into_iter().zip(answer) {
            inner.registers[number] = value.into();
        }
        inner.skip(session);
    }

    fn on_read_of_register(&self, inner: &mut Inner, session: &Session) {
        let number = inner.registers[RCX] as u32;
        let Some(value) = registers::get(inner, session, number) else { return inner.refuse() };
        (inner.registers[RAX], inner.registers[RDX]) = halves(value);
        inner.skip(session);
    }

    fn on_write_of_register(&self, inner: &mut Inner, session: &Session) {
        let number = inner.registers[RCX] as u32;
        let value = inner.registers[RAX] & 0xFFFF_FFFF | inner.registers[RDX] << 32;
        match registers::set(inner, session, &self.machine, number, value) {
            Some(()) => inner.skip(session),
            None => inner.refuse(),
        }
    }

    fn on_state_choice(&self, inner: &mut Inner, session: &Session) {
        const RING: u32 = 5;
        const SS_RIGHTS: u32 = GUEST_ES_RIGHTS + 4;
        let value = inner.registers[RAX] & 0xFFFF_FFFF | inner.registers[RDX] << 32;
        let is_allowed = inner.registers[RCX] as u32 == 0
            && session.get(SS_RIGHTS) >> RING & 3 == 0
            && features::is_state_possible(value, self.support.state);
        if !is_allowed {
            return inner.refuse();
        }
        inner.state = value;
        inner.skip(session);
    }

    fn use_chip(&self, inner: &mut Inner, port: u16, is_in: bool) -> bool {
        if !is_in {
            return self.machine.write_port(port, inner.registers[RAX] as u8).is_some();
        }
        let value = self.machine.read_port(port);
        if let Some(value) = value {
            inner.registers[RAX] = inner.registers[RAX] & !0xFF | u64::from(value);
        }
        value.is_some()
    }

    fn on_port(&self, inner: &mut Inner, session: &Session) -> Next {
        const DOWNWARDS: u64 = 1 << 10;
        let qualification = session.get(EXIT_QUALIFICATION);
        let bytes = (qualification & 7) as usize + 1;
        let has = |bit: u32| qualification >> bit & 1 != 0;
        let (is_in, is_string, is_repeated) = (has(3), has(4), has(5));
        let port = (qualification >> 16) as u16;
        if !is_string && bytes == 1 && self.has_chips && self.use_chip(inner, port, is_in) {
            inner.skip(session);
            return Next::Enter;
        }
        if !is_string {
            if is_in {
                inner.waits = Waits::Port { bytes };
            } else {
                self.page.put_data(&inner.registers[RAX].to_le_bytes()[..bytes]);
                inner.skip(session);
            }
            return Next::Leave(Leaving::Port { is_out: !is_in, bytes: bytes as u8, port, count: 1 });
        }
        let address_bytes = 2 << (session.get(EXIT_INSTRUCTION_INFORMATION) >> 7 & 3);
        let address = session.get(GUEST_LINEAR_ADDRESS);
        let left = inner.registers[RCX] & guests::arithmetic::mask(address_bytes);
        if is_repeated && left == 0 {
            inner.skip(session);
            return Next::Enter;
        }
        let is_single = !is_repeated || session.get(GUEST_RFLAGS) & DOWNWARDS != 0;
        let in_page = ((PAGE - address % PAGE) as usize / bytes).clamp(1, MOST_AT_ONCE / bytes);
        let count = if is_single { 1 } else { in_page.min(usize::try_from(left).unwrap_or(in_page)) };
        if is_in {
            inner.waits = Waits::Ports { bytes, count, address, address_bytes };
            return Next::Leave(Leaving::Port { is_out: false, bytes: bytes as u8, port, count: count as u32 });
        }
        Next::WriteStrings { bytes, port, count, address, address_bytes }
    }

    pub fn advance_strings(
        &self,
        inner: &mut Inner,
        session: &Session,
        is_in: bool,
        [bytes, count, address_bytes]: [usize; 3],
    ) {
        const DOWNWARDS: u64 = 1 << 10;
        const IS_REPEATED: u64 = 1 << 5;
        let mask = guests::arithmetic::mask(address_bytes);
        let moved = (bytes * count) as i64;
        let moved = if session.get(GUEST_RFLAGS) & DOWNWARDS != 0 { -moved } else { moved };
        let mut change = |number: usize, by: i64| {
            let kept = if address_bytes == 2 { inner.registers[number] & !mask } else { 0 };
            inner.registers[number] = kept | inner.registers[number].wrapping_add_signed(by) & mask;
            inner.registers[number] & mask
        };
        change(if is_in { RDI } else { RSI }, moved);
        let is_repeated = session.get(EXIT_QUALIFICATION) & IS_REPEATED != 0;
        if !is_repeated || change(RCX, -(count as i64)) == 0 {
            inner.skip(session);
        }
    }

    pub fn on_exit(&self, inner: &mut Inner, session: &Session) -> Next {
        const IS_WRITE: u64 = 1 << 1;
        const HAS_ADDRESS: u64 = 1 << 7;
        const IS_TRANSLATED: u64 = 1 << 8;
        inner.keep_unsent(session);
        let reason = session.get(EXIT_REASON) as u32;
        if reason & reason::ENTRY_FAILED != 0 {
            return Next::Leave(Leaving::EntryFailed { reason: reason.into() });
        }
        self.machine.count_exit(reason & 0xFFFF);
        match reason & 0xFFFF {
            reason::EXCEPTION_OR_NMI => {
                if session.get(EXIT_EVENT) as u32 & event::KIND == event::NMI {
                    session.pass_on_nmi();
                }
                return Next::Enter;
            }
            reason::EXTERNAL_INTERRUPT => return Next::LookOutside,
            reason::TRIPLE_FAULT => return Next::Leave(Leaving::Shutdown),
            reason::INTERRUPT_WINDOW | reason::NMI_WINDOW => return Next::LookOutside,
            reason::TIMER => {}
            reason::CPUID => self.on_cpuid(inner, session),
            reason::HLT => {
                inner.skip(session);
                if self.has_chips {
                    self.seat.mode.store(mode::HALTED, SeqCst);
                    return Next::LookOutside;
                }
                let has_reason_to_go_on = inner.events.has_nmi
                    || inner.events.interrupt.is_some() && session.get(GUEST_RFLAGS) & INTERRUPTS_ON != 0;
                return if has_reason_to_go_on { Next::Enter } else { Next::Leave(Leaving::Halt) };
            }
            // All of the guest's memory is cached as the kernel's is, so there is nothing to write back.
            reason::INVD | reason::WBINVD => inner.skip(session),
            reason::CONTROL_REGISTER => return self.on_control_register(inner, session),
            reason::DEBUG_REGISTER => return self.on_debug_register(inner, session),
            reason::IO => return self.on_port(inner, session),
            reason::RDMSR => self.on_read_of_register(inner, session),
            reason::WRMSR => self.on_write_of_register(inner, session),
            reason::RDPMC => inner.refuse(),
            reason::XSETBV => {
                self.on_state_choice(inner, session);
                // The new choice counts from the next session on.
                return Next::LookOutside;
            }
            reason::EPT_VIOLATION => {
                let qualification = session.get(EXIT_QUALIFICATION);
                return Next::Access {
                    address: session.get(GUEST_PHYSICAL_ADDRESS),
                    is_write: qualification & IS_WRITE != 0,
                    is_walk: qualification & (HAS_ADDRESS | IS_TRANSLATED) == HAS_ADDRESS,
                };
            }
            reason::GETSEC
            | reason::MWAIT
            | reason::MONITOR
            | reason::VMCALL..=reason::VMXON
            | reason::INVEPT
            | reason::INVVPID => inner.events.exception = Some((UNDEFINED, None)),
            other => {
                const NOT_EXPECTED: u32 = 4;
                log!("[guests] a virtual CPU stopped for a reason that nobody knows: {other}");
                let details = [other.into(), session.get(EXIT_QUALIFICATION)];
                return Next::Leave(Leaving::Unknown { kind: NOT_EXPECTED, details });
            }
        }
        Next::Enter
    }
}
