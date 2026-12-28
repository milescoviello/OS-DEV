use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use guests::controls::field::*;
use guests::controls::{entry, event, primary};
use guests::decode::{Mode, State};
use guests::features::Entry;
use guests::paging::Paging;
use guests::segments::Segment;

use super::memory::Machine;
use super::registers::Kept;
use super::seat::{Seat, mode};
use super::session::{self, CR2, REGISTERS, Session};
use super::shared_page::SharedPage;
use super::support::Support;
use crate::cpu::{self, fpu};
use crate::lock::TaskLock;
use crate::memory::frames::Frame;
use crate::memory::window;

pub const RSP: usize = 4;
const RESERVED_FLAG: u64 = 1 << 1;
pub const INTERRUPTS_ON: u64 = 1 << 9;
const SINGLE_STEP: u64 = 1 << 8;
const ONE_INSTRUCTION_LONGER: u64 = 3;
pub const NMI_IS_BLOCKED: u64 = 1 << 3;
pub const PAGING: u64 = 1 << 31;
const PROTECTED: u64 = 1 << 0;
const NUMERIC_ERRORS: u64 = 1 << 5;
const TASK_SWITCHED: u64 = 1 << 3;
const LONG_ENTRIES: u64 = 1 << 5;
const VMXE: u64 = 1 << 13;
const PAGE_GLOBAL: u64 = 1 << 7;
pub const LONG_MODE: u64 = 1 << 8;
pub const LONG_MODE_ACTIVE: u64 = 1 << 10;
const NO_LINK: u64 = u64::MAX;
const PARTS_AT: usize = 512;
const X87_AND_SSE: u8 = 3;
const DEBUG_RESET: u64 = 0xFFFF_0FF0;
const STEPPED: u64 = 1 << 14;
const WATCHED: u64 = 0xFF;

pub const PAGE_FAULT: u8 = 14;
pub const GENERAL_PROTECTION: u8 = 13;
pub const UNDEFINED: u8 = 6;
const DEBUG: u8 = 1;

#[derive(Clone, Copy, Debug, Default)]
pub struct Event {
    pub information: u32,
    pub error: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Events {
    pub sent: Option<Event>,
    pub exception: Option<(u8, Option<u32>)>,
    pub interrupt: Option<u8>,
    pub has_nmi: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Waits {
    Nothing,
    Port { bytes: usize },
    Ports { bytes: usize, count: usize, address: u64, address_bytes: usize },
    Device { address: u64, bytes: usize },
}

/// Outside of `run`, the program's floating-point state is in the registers and the guest's in its page.
pub struct Inner {
    pub form: Frame,
    pub exchanged: Frame,
    pub registers: [u64; REGISTERS],
    pub float_state: Frame,
    own_float_state: Frame,
    pub state: u64,
    pub priority: u64,
    pub apic_base: u64,
    pub debug: [u64; 4],
    pub debug_status: u64,
    pub features: Vec<Entry>,
    pub kept: Kept,
    pub events: Events,
    pub waits: Waits,
    pub answer: Option<(u64, u64)>,
    pub can_interrupt: bool,
    pub interrupts_are_on: bool,
    number: AddressSpace,
    last_cpu: Option<usize>,
    pub forgets_addresses: bool,
}

/// Its next owner starts on each CPU by forgetting what the last one left there.
struct AddressSpace(u16);

const MOST_SPACES: usize = 1024;
static SPACES: [AtomicU64; MOST_SPACES / 64] = {
    let mut words = [const { AtomicU64::new(0) }; MOST_SPACES / 64];
    // The hardware keeps zero for the kernel itself.
    words[0] = AtomicU64::new(1);
    words
};

impl AddressSpace {
    fn take() -> Option<Self> {
        let is_taken = |number: &usize| {
            let bit = 1 << (number % 64);
            SPACES[number / 64].fetch_or(bit, Relaxed) & bit == 0
        };
        (0..MOST_SPACES).find(is_taken).map(|number| Self(number as u16))
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        SPACES[usize::from(self.0) / 64].fetch_and(!(1 << (self.0 % 64)), Relaxed);
    }
}

pub struct Cpu {
    pub machine: Arc<Machine>,
    pub page: SharedPage,
    pub inner: TaskLock<Inner>,
    pub support: &'static Support,
    pub seat: Arc<Seat>,
    pub number: u32,
    pub has_chips: bool,
}

impl Drop for Cpu {
    fn drop(&mut self) {
        self.machine.give_number_back(self.number);
    }
}

impl Cpu {
    pub fn new(support: &'static Support, machine: Arc<Machine>, number: u32) -> Option<Self> {
        let form = Frame::zeroed()?;
        Session::start_form(support, &form)?;
        let float_state = Frame::zeroed()?;
        let (empty, len) =
            if support.state == 0 { (fpu::empty_small(), PARTS_AT) } else { (fpu::empty_whole(), fpu::state_size()) };
        let place = window::<u8>(float_state.address());
        // SAFETY: each template has room for the state that this kernel saves with it, which is a page at most.
        unsafe {
            place.copy_from_nonoverlapping(empty, len);
            place.add(PARTS_AT).write(place.add(PARTS_AT).read() | X87_AND_SSE);
        }
        let mut inner = Inner {
            form,
            exchanged: Frame::zeroed()?,
            registers: [0; REGISTERS],
            float_state,
            own_float_state: Frame::zeroed()?,
            state: 1,
            priority: 0,
            apic_base: 0xFEE0_0800 | if number == 0 { 0x100 } else { 0 },
            debug: [0; 4],
            debug_status: DEBUG_RESET,
            features: Vec::new(),
            kept: Kept::new(),
            events: Events::default(),
            waits: Waits::Nothing,
            answer: None,
            can_interrupt: false,
            interrupts_are_on: false,
            number: AddressSpace::take()?,
            last_cpu: None,
            forgets_addresses: true,
        };
        session::fill_exchanged(&inner.exchanged);
        inner.fill_form(support, &machine)?;
        let has_chips = machine.has_chips();
        let first_mode = if has_chips && number != 0 { mode::IS_NEW } else { mode::RUNS };
        let seat = Arc::new(Seat::new(number as u8, first_mode));
        machine.add_seat(number, seat.clone())?;
        Some(Self { machine, page: SharedPage::new()?, inner: TaskLock::new(inner), support, seat, number, has_chips })
    }
}

fn segment_field(first: u32, index: usize) -> u32 {
    first + 2 * index as u32
}

impl Inner {
    fn fill_form(&mut self, support: &Support, machine: &Machine) -> Option<()> {
        const FOUR_LEVELS_WRITTEN_BACK: u64 = 3 << 3 | 6;
        const KEEPS_TRACK: u64 = 1 << 6;
        const USUAL_TYPES: u64 = 0x0007_0406_0007_0406;
        let session = Session::begin(support, &self.form)?;
        session.set_lists(support, &self.exchanged);
        let track = if support.marks_dirty { KEEPS_TRACK } else { 0 };
        for (field, value) in [
            (PIN_CONTROLS, support.pin.into()),
            (PRIMARY_CONTROLS, support.primary.into()),
            (SECONDARY_CONTROLS, support.secondary.into()),
            (EXIT_CONTROLS, support.exit.into()),
            (ENTRY_CONTROLS, support.entry.into()),
            (MSR_BITMAP, support.register_map),
            (VPID, self.number.0.into()),
            (EPT_POINTER, machine.root() | FOUR_LEVELS_WRITTEN_BACK | track),
            (LINK_POINTER, NO_LINK),
            (GUEST_PAT, USUAL_TYPES),
            (TIMER_VALUE, u32::MAX.into()),
            (CR0_MASK, !TASK_SWITCHED),
            (CR4_MASK, !PAGE_GLOBAL),
            (TSC_OFFSET, machine.offset_for_counter(0)),
        ] {
            session.set(field, value);
        }
        for field in [EXCEPTION_BITMAP, GUEST_DEBUGCTL] {
            session.set(field, 0);
        }
        self.reset(&session);
        Some(())
    }

    pub fn reset(&mut self, session: &Session) {
        const FAMILY_AND_MODEL: usize = 2;
        self.registers = [0; REGISTERS];
        self.registers[FAMILY_AND_MODEL] = 0x600;
        (self.events, self.waits, self.answer) = (Events::default(), Waits::Nothing, None);
        (self.priority, self.debug, self.state, self.forgets_addresses) = (0, [0; 4], 1, true);
        session.set_debug_status(DEBUG_RESET);
        for field in [
            GUEST_ACTIVITY,
            GUEST_INTERRUPTIBILITY,
            GUEST_PENDING_DEBUG,
            GUEST_CR3,
            GUEST_EFER,
            GUEST_GDTR_BASE,
            GUEST_IDTR_BASE,
            GUEST_RSP,
            GUEST_SYSENTER_CS,
            GUEST_SYSENTER_ESP,
            GUEST_SYSENTER_EIP,
        ] {
            session.set(field, 0);
        }
        for (field, value) in [(GUEST_DR7, 0x400), (GUEST_RFLAGS, RESERVED_FLAG), (GUEST_RIP, 0xFFF0)] {
            session.set(field, value);
        }
        let real = |selector, base, kind| Segment {
            base,
            limit: 0xFFFF,
            selector,
            kind,
            is_present: true,
            is_code_or_data: true,
            ..Segment::default()
        };
        for index in 0..6 {
            set_segment(session, index, &if index == 1 { real(0xF000, 0xFFFF_0000, 0xB) } else { real(0, 0, 3) });
        }
        set_segment(session, 6, &Segment { is_code_or_data: false, ..real(0, 0, 2) });
        set_segment(session, 7, &Segment { is_code_or_data: false, ..real(0, 0, 11) });
        session.set(GUEST_GDTR_LIMIT, 0xFFFF);
        session.set(GUEST_IDTR_LIMIT, 0xFFFF);
        set_control_4(session, 0);
        set_long_mode(session, 0);
        set_control_0(session, 0x6000_0010);
        self.note_state(session);
    }

    pub fn start_at(&mut self, session: &Session, vector: u8) {
        const CODE: usize = 1;
        let place = u64::from(vector) << 12;
        let before = segment(session, CODE);
        set_segment(session, CODE, &Segment { selector: u16::from(vector) << 8, base: place, ..before });
        session.set(GUEST_RIP, 0);
    }

    pub fn swap_float_state(&mut self, support: &Support, to_guest: bool) {
        let (from, to) = if to_guest {
            (&self.own_float_state, &self.float_state)
        } else {
            (&self.float_state, &self.own_float_state)
        };
        // SAFETY: both are whole pages, and what is in them was saved here or checked when the program set it.
        unsafe {
            if support.state == 0 {
                fpu::save_small(window(from.address()));
                fpu::restore_small(window(to.address()));
            } else {
                fpu::save(window(from.address()));
                fpu::restore(window(to.address()));
            }
        }
    }

    pub fn session(&self, support: &Support) -> Option<Session> {
        Session::begin(support, &self.form)
    }

    pub fn state(&self, session: &Session) -> State {
        const IS_64_BIT: u64 = 1 << 13;
        const IS_32_BIT: u64 = 1 << 14;
        let rights = session.get(segment_field(GUEST_ES_RIGHTS, 1));
        let is_long = session.get(GUEST_EFER) & LONG_MODE_ACTIVE != 0;
        let mode = match (is_long && rights & IS_64_BIT != 0, rights & IS_32_BIT != 0) {
            (true, _) => Mode::Bits64,
            (false, true) => Mode::Bits32,
            (false, false) => Mode::Bits16,
        };
        let mut registers: [u64; 16] = core::array::from_fn(|at| self.registers[at]);
        registers[RSP] = session.get(GUEST_RSP);
        State {
            registers,
            rip: session.get(GUEST_RIP),
            flags: session.get(GUEST_RFLAGS),
            bases_of_es_cs_ss_ds_fs_gs: core::array::from_fn(|at| session.get(segment_field(GUEST_ES_BASE, at))),
            mode,
        }
    }

    pub fn set_state(&mut self, session: &Session, state: &State) {
        self.registers[..16].copy_from_slice(&state.registers);
        session.set(GUEST_RSP, state.registers[RSP]);
        session.set(GUEST_RFLAGS, state.flags | RESERVED_FLAG);
        self.go_to(session, state.rip);
    }

    /// The instruction before could have kept interrupts out for one more, and a debugger wants to see each one.
    fn go_to(&mut self, session: &Session, rip: u64) {
        session.set(GUEST_RIP, rip);
        session.set(GUEST_INTERRUPTIBILITY, session.get(GUEST_INTERRUPTIBILITY) & !ONE_INSTRUCTION_LONGER);
        if session.get(GUEST_RFLAGS) & SINGLE_STEP != 0 {
            session.set_debug_status(session.debug_status() | STEPPED);
            self.events.exception = Some((DEBUG, None));
        }
    }

    pub fn skip(&mut self, session: &Session) {
        let next = session.get(GUEST_RIP).wrapping_add(session.get(EXIT_INSTRUCTION_LENGTH));
        let is_long = session.get(GUEST_EFER) & LONG_MODE_ACTIVE != 0;
        self.go_to(session, if is_long { next } else { next & 0xFFFF_FFFF });
    }

    pub fn paging(session: &Session) -> Paging {
        Paging {
            cr0: control_0(session),
            cr3: session.get(GUEST_CR3),
            cr4: control_4(session),
            efer: session.get(GUEST_EFER),
        }
    }

    pub fn refuse(&mut self) {
        self.events.exception = Some((GENERAL_PROTECTION, Some(0)));
    }

    pub fn page_fault(&mut self, address: u64, error: u32) {
        self.registers[CR2] = address;
        self.events.exception = Some((PAGE_FAULT, Some(error)));
    }

    pub fn prepare(&mut self, session: &mut Session, support: &Support, machine: &Machine) {
        let this = cpu::this();
        session.set_own_state(support, &self.exchanged);
        if machine.is_outdated_on(this) {
            session.forget_memory(session.get(EPT_POINTER));
        }
        if self.last_cpu != Some(this) || self.forgets_addresses {
            session.forget_addresses(self.number.0);
            (self.last_cpu, self.forgets_addresses) = (Some(this), false);
        }
        if support.state != 0 {
            session.use_state(self.state);
        }
        session.set_debug_status(self.debug_status);
        if session.get(GUEST_DR7) & WATCHED != 0 {
            session.watch(self.debug);
        }
    }

    fn send(&self, session: &Session, event: Event) {
        let Event { information, error, len } = event;
        session.set(ENTRY_EVENT, information.into());
        session.set(ENTRY_EVENT_ERROR, error.into());
        session.set(ENTRY_INSTRUCTION_LENGTH, len.into());
    }

    fn send_exception(&self, session: &Session, vector: u8, error: Option<u32>) {
        let has_errors = session.get(GUEST_CR0) & PROTECTED != 0;
        let error = error.filter(|_| has_errors);
        let with_error = if error.is_some() { event::HAS_ERROR } else { 0 };
        let information = event::IS_VALID | event::EXCEPTION | with_error | u32::from(vector);
        self.send(session, Event { information, error: error.unwrap_or(0), len: 0 });
    }

    fn is_open(&self, session: &Session) -> bool {
        let Events { sent, exception, interrupt, has_nmi } = self.events;
        sent.is_none()
            && exception.is_none()
            && interrupt.is_none()
            && !has_nmi
            && session.get(GUEST_RFLAGS) & INTERRUPTS_ON != 0
            && session.get(GUEST_INTERRUPTIBILITY) & ONE_INSTRUCTION_LONGER == 0
    }

    pub fn send_events(&mut self, session: &Session, chips: Option<&Cpu>, wants_window: bool) {
        let blocked = session.get(GUEST_INTERRUPTIBILITY);
        let is_held = blocked & ONE_INSTRUCTION_LONGER != 0;
        if let Some(cpu) = chips.filter(|_| self.is_open(session)) {
            self.events.interrupt = cpu.machine.take_interrupt(&cpu.seat, cpu.number);
        }
        if let Some(event) = self.events.sent.take() {
            if event.information & event::KIND == event::NMI {
                session.set(GUEST_INTERRUPTIBILITY, blocked & !NMI_IS_BLOCKED);
            }
            self.send(session, event);
        } else if let Some((vector, error)) = self.events.exception.take() {
            self.send_exception(session, vector, error);
        } else if self.events.has_nmi && !is_held && blocked & NMI_IS_BLOCKED == 0 {
            self.events.has_nmi = false;
            self.send(session, Event { information: event::IS_VALID | event::NMI | 2, error: 0, len: 0 });
        } else if let Some(vector) = self.events.interrupt
            && !is_held
            && session.get(GUEST_RFLAGS) & INTERRUPTS_ON != 0
        {
            self.events.interrupt = None;
            self.send(
                session,
                Event { information: event::IS_VALID | event::EXTERNAL | u32::from(vector), error: 0, len: 0 },
            );
        }
        let mut controls = session.get(PRIMARY_CONTROLS) as u32 & !(primary::INTERRUPT_WINDOW | primary::NMI_WINDOW);
        let has_more = chips.is_some_and(|cpu| cpu.machine.has_interrupt(&cpu.seat, cpu.number));
        if self.events.interrupt.is_some() || has_more || wants_window {
            controls |= primary::INTERRUPT_WINDOW;
        }
        if self.events.has_nmi {
            controls |= primary::NMI_WINDOW;
        }
        session.set(PRIMARY_CONTROLS, controls.into());
    }

    pub fn keep_unsent(&mut self, session: &Session) {
        let information = session.get(VECTORING_EVENT) as u32;
        if information & event::IS_VALID != 0 {
            let error = session.get(VECTORING_EVENT_ERROR) as u32;
            let len = session.get(EXIT_INSTRUCTION_LENGTH) as u32;
            const MEANINGFUL: u32 = event::IS_VALID | event::HAS_ERROR | event::KIND | 0xFF;
            self.events.sent = Some(Event { information: information & MEANINGFUL, error, len });
        }
    }

    pub fn note_state(&mut self, session: &Session) {
        self.debug_status = session.debug_status();
        self.interrupts_are_on = session.get(GUEST_RFLAGS) & INTERRUPTS_ON != 0;
        self.can_interrupt =
            self.interrupts_are_on && session.get(GUEST_INTERRUPTIBILITY) & ONE_INSTRUCTION_LONGER == 0;
    }

    pub fn is_ready_for_interrupt(&self) -> bool {
        let Events { sent, exception, interrupt, .. } = self.events;
        self.can_interrupt && sent.is_none() && exception.is_none() && interrupt.is_none()
    }

    /// The four entries at the top of the older three-level form live in the CPU, which reads them only itself when the
    /// guest changes the register that leads to them.
    pub fn load_pointers(&mut self, support: &Support, machine: &Machine) -> Option<()> {
        const PRESENT: u64 = 1;
        let session = self.session(support)?;
        let paging = Self::paging(&session);
        drop(session);
        let is_old = paging.cr0 & PAGING != 0 && paging.cr4 & LONG_ENTRIES != 0 && paging.efer & LONG_MODE_ACTIVE == 0;
        if !is_old {
            return Some(());
        }
        let mut entries = [0; 32];
        machine.read(paging.cr3 & 0xFFFF_FFE0, &mut entries).then_some(())?;
        let session = self.session(support)?;
        for (index, entry) in entries.as_chunks().0.iter().enumerate() {
            let entry = u64::from_le_bytes(*entry);
            session.set(GUEST_PDPTE0 + 2 * index as u32, if entry & PRESENT != 0 { entry } else { 0 });
        }
        Some(())
    }
}

pub fn segment(session: &Session, index: usize) -> Segment {
    let get = |first| session.get(segment_field(first, index));
    Segment::from_parts(
        get(GUEST_ES_SELECTOR) as u16,
        get(GUEST_ES_BASE),
        get(GUEST_ES_LIMIT) as u32,
        get(GUEST_ES_RIGHTS) as u32,
    )
}

pub fn set_segment(session: &Session, index: usize, segment: &Segment) {
    const TASK_STATE: usize = 7;
    const LOCAL_TABLE: usize = 6;
    const ACCESSED: u32 = 1;
    let set = |first, value| session.set(segment_field(first, index), value);
    let rights = segment.rights();
    // The hardware wants code and data marked as used, which programs forget.
    let rights = if index == LOCAL_TABLE || segment.is_unusable { rights } else { rights | ACCESSED };
    let rights = if index == TASK_STATE { rights & !(1 << 16) | 2 } else { rights };
    set(GUEST_ES_SELECTOR, segment.selector.into());
    set(GUEST_ES_BASE, segment.base);
    set(GUEST_ES_LIMIT, segment.limit.into());
    set(GUEST_ES_RIGHTS, rights.into());
}

pub fn control_0(session: &Session) -> u64 {
    session.get(CR0_SHADOW) & !TASK_SWITCHED | session.get(GUEST_CR0) & TASK_SWITCHED
}

pub fn control_4(session: &Session) -> u64 {
    session.get(CR4_SHADOW) & !PAGE_GLOBAL | session.get(GUEST_CR4) & PAGE_GLOBAL
}

pub fn set_control_0(session: &Session, value: u64) {
    session.set(CR0_SHADOW, value);
    session.set(GUEST_CR0, value | NUMERIC_ERRORS);
}

pub fn set_control_4(session: &Session, value: u64) {
    session.set(CR4_SHADOW, value);
    session.set(GUEST_CR4, value | VMXE);
}

pub fn set_long_mode(session: &Session, features: u64) {
    session.set(GUEST_EFER, features);
    let is_on = features & LONG_MODE_ACTIVE != 0;
    let controls = session.get(ENTRY_CONTROLS) as u32 & !entry::GUEST_IS_64_BIT;
    session.set(ENTRY_CONTROLS, (controls | if is_on { entry::GUEST_IS_64_BIT } else { 0 }).into());
}
