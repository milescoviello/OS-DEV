use core::sync::atomic::Ordering::SeqCst;

use guests::controls::field::{GUEST_RIP, TIMER_VALUE};

use super::cpu::{Cpu, Inner, Waits};
use super::exits::Next;
use super::memory::Found;
use super::seat::mode;
use super::session::Session;
use super::shared_page::{Leaving, MOST_AT_ONCE};
use crate::lock::with_interrupts;
use crate::wait::is_interrupted;
use crate::{task, timer};

const RAX: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    IsInterrupted,
    HasNoUnit,
}

type Left = Option<Result<Leaving, Failed>>;

impl Cpu {
    fn finish_last(&self, inner: &mut Inner) -> Left {
        match core::mem::replace(&mut inner.waits, Waits::Nothing) {
            Waits::Nothing => None,
            Waits::Port { bytes } => {
                let mut value = [0; 8];
                self.page.data(&mut value[..bytes]);
                let kept = if bytes == 4 { 0 } else { inner.registers[RAX] & !guests::arithmetic::mask(bytes) };
                inner.registers[RAX] = kept | u64::from_le_bytes(value);
                let Some(session) = inner.session(self.support) else { return Some(Err(Failed::HasNoUnit)) };
                inner.skip(&session);
                inner.note_state(&session);
                None
            }
            Waits::Ports { bytes, count, address, address_bytes } => {
                let mut data = [0; MOST_AT_ONCE];
                let data = &mut data[..bytes * count];
                self.page.data(data);
                if let Err(leaving) = self.copy_strings(inner, address, data, true) {
                    return leaving.map(Ok);
                }
                let Some(session) = inner.session(self.support) else { return Some(Err(Failed::HasNoUnit)) };
                self.advance_strings(inner, &session, true, [bytes, count, address_bytes]);
                inner.note_state(&session);
                None
            }
            Waits::Device { address, bytes } => {
                let value = self.page.device_data() & guests::arithmetic::mask(bytes);
                inner.answer = Some((address, value));
                self.emulate(inner).map(Ok)
            }
        }
    }

    fn run_until_exit(&self, inner: &mut Inner) -> Result<Next, Failed> {
        let mut session = inner.session(self.support).ok_or(Failed::HasNoUnit)?;
        inner.prepare(&mut session, self.support, &self.machine);
        self.seat.enter();
        let next = self.run_here(inner, &mut session);
        self.seat.leave();
        inner.note_state(&session);
        Ok(next)
    }

    fn set_timer(&self, session: &Session, tick: Option<u64>) {
        const NEVER: u64 = u32::MAX as u64;
        let Some(shift) = self.support.timer_shift else { return };
        let left = tick.map(|tick| tick.saturating_sub(timer::ns()) * timer::cycles_per_ms() / timer::NS_PER_MS);
        session.set(TIMER_VALUE, left.map_or(NEVER, |cycles| (cycles >> shift).min(NEVER)));
    }

    fn run_here(&self, inner: &mut Inner, session: &mut Session) -> Next {
        let chips = self.has_chips.then_some(self);
        loop {
            if self.has_chips {
                let tick = self.machine.run_timers_until_next(&self.seat, self.number);
                self.set_timer(session, tick);
                inner.events.has_nmi |= self.seat.has_nmi.swap(false, SeqCst);
                if self.seat.has_message() {
                    return Next::LookOutside;
                }
            }
            inner.send_events(session, chips, self.page.wants_window());
            if let Err(error) = session.enter(&mut inner.registers) {
                return Next::Leave(Leaving::EntryFailed { reason: error.0 | session.get(GUEST_RIP) << 32 });
            }
            let next = self.on_exit(inner, session);
            if !matches!(next, Next::Enter) {
                return next;
            }
        }
    }

    fn take_messages(&self, inner: &mut Inner) -> Result<(), Failed> {
        let (has_reset, start) = self.seat.take_reset_and_start();
        if has_reset {
            let session = inner.session(self.support).ok_or(Failed::HasNoUnit)?;
            inner.reset(&session);
            self.seat.apic.lock().reset(self.number as u8);
            let next = if self.number == 0 { mode::RUNS } else { mode::WAITS_FOR_START };
            self.seat.mode.store(next, SeqCst);
        }
        if let Some(vector) = start.filter(|_| self.seat.mode.load(SeqCst) == mode::WAITS_FOR_START) {
            let session = inner.session(self.support).ok_or(Failed::HasNoUnit)?;
            inner.start_at(&session, vector);
            self.seat.mode.store(mode::RUNS, SeqCst);
        }
        Ok(())
    }

    fn has_reason_to_run(&self, inner: &Inner) -> bool {
        match self.seat.mode.load(SeqCst) {
            mode::RUNS => true,
            mode::HALTED => {
                inner.events.has_nmi
                    || self.seat.has_nmi.load(SeqCst)
                    || inner.interrupts_are_on && self.machine.has_interrupt(&self.seat, self.number)
            }
            _ => false,
        }
    }

    fn wait_until_it_can_run(&self, inner: &mut Inner) -> Result<(), Failed> {
        loop {
            self.take_messages(inner)?;
            let tick = self.machine.run_timers_until_next(&self.seat, self.number);
            if self.has_reason_to_run(inner) {
                self.seat.mode.store(mode::RUNS, SeqCst);
                return Ok(());
            }
            if is_interrupted() {
                return Err(Failed::IsInterrupted);
            }
            self.seat.join();
            if !self.seat.has_message() && !self.has_reason_to_run(inner) {
                match tick {
                    Some(tick) => task::sleep_until_woken(tick.saturating_sub(timer::ns()).div_ceil(timer::NS_PER_MS)),
                    None => task::block(),
                }
            }
            self.seat.leave_waiters();
        }
    }

    fn step_outside(&self, inner: &mut Inner, next: Next) -> Left {
        match next {
            Next::Enter => None,
            // Interrupts that ended the session arrive here, and the scheduler can put another task first.
            Next::LookOutside => {
                with_interrupts(|| ());
                None
            }
            Next::LoadPointers => {
                inner.load_pointers(self.support, &self.machine);
                None
            }
            Next::Access { address, is_write, is_walk } => match self.machine.bring_in(address, is_write) {
                Found::Memory => None,
                Found::Device if !is_walk => self.emulate(inner).map(Ok),
                Found::Device | Found::Nothing => {
                    const NO_MEMORY: u32 = 1;
                    Some(Ok(Leaving::Unknown { kind: NO_MEMORY, details: [address, is_write.into()] }))
                }
            },
            Next::WriteStrings { bytes, port, count, address, address_bytes } => {
                let mut data = [0; MOST_AT_ONCE];
                let data = &mut data[..bytes * count];
                if let Err(leaving) = self.copy_strings(inner, address, data, false) {
                    return leaving.map(Ok);
                }
                self.page.put_data(data);
                let Some(session) = inner.session(self.support) else { return Some(Err(Failed::HasNoUnit)) };
                self.advance_strings(inner, &session, false, [bytes, count, address_bytes]);
                inner.note_state(&session);
                Some(Ok(Leaving::Port { is_out: true, bytes: bytes as u8, port, count: count as u32 }))
            }
            Next::Leave(leaving) => Some(Ok(leaving)),
        }
    }

    fn run_steps(&self, inner: &mut Inner) -> Result<Leaving, Failed> {
        loop {
            if is_interrupted() {
                return Err(Failed::IsInterrupted);
            }
            if self.has_chips {
                self.wait_until_it_can_run(inner)?;
            } else if self.page.wants_window() && inner.is_ready_for_interrupt() {
                return Ok(Leaving::WindowIsOpen);
            }
            let next = self.run_until_exit(inner)?;
            if let Some(result) = self.step_outside(inner, next) {
                return result;
            }
        }
    }

    pub fn run(&self) -> Result<(), Failed> {
        let mut inner = self.inner.lock();
        let inner = &mut *inner;
        let mut result = self.finish_last(inner);
        if result.is_none() && self.page.leaves_at_once() {
            result = Some(Err(Failed::IsInterrupted));
        }
        let result = result.unwrap_or_else(|| {
            inner.priority = self.page.priority() & 0xF;
            inner.swap_float_state(self.support, true);
            let result = self.run_steps(inner);
            inner.swap_float_state(self.support, false);
            result
        });
        self.page.show_state(inner.is_ready_for_interrupt(), inner.interrupts_are_on, inner.priority, inner.apic_base);
        match result {
            Ok(leaving) => self.page.leave(leaving),
            Err(Failed::IsInterrupted) => self.page.leave(Leaving::Interrupted),
            Err(Failed::HasNoUnit) => {}
        }
        result.map(drop)
    }
}
