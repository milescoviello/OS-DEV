use alloc::sync::Arc;
use alloc::vec::Vec;

use guests::io_apic::{ADDRESS, IoApic, PINS};
use guests::local_apic::Effect;
use guests::messages::{Kind, Message};
use guests::pic::Pics;
use guests::pit::Pit;

use super::memory::Machine;
use super::seat::Seat;
use crate::timer;

const APIC_PAGE: u64 = 0xF_FFFF_F000;
const APIC_IS_ON: u64 = 1 << 11;
const TIMER_LINE: u32 = 0;
pub const MOST_ROUTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    Pic(u8),
    IoApic(usize),
    Message(Message),
}

#[derive(Clone, Copy, Debug)]
pub struct Route {
    pub line: u32,
    pub goal: Goal,
}

pub struct Chips {
    pub pics: Pics,
    pub io_apic: IoApic,
    pub pit: Option<Pit>,
    routes: Vec<Route>,
}

impl Chips {
    pub fn new() -> Option<Self> {
        const OLD_LINES: usize = 16;
        let mut routes = Vec::new();
        routes.try_reserve(OLD_LINES + PINS).ok()?;
        routes.extend((0..OLD_LINES as u32).map(|line| Route { line, goal: Goal::Pic(line as u8) }));
        routes.extend((0..PINS).map(|pin| Route { line: pin as u32, goal: Goal::IoApic(pin) }));
        Some(Self { pics: Pics::new(), io_apic: IoApic::new(), pit: None, routes })
    }

    pub fn set_routes(&mut self, routes: Vec<Route>) -> Option<()> {
        (routes.len() <= MOST_ROUTES).then(|| self.routes = routes)
    }
}

impl Machine {
    pub fn has_chips(&self) -> bool {
        self.chips.lock().is_some()
    }

    fn deliver_to(&self, seat: &Seat, message: Message) {
        match message.kind {
            Kind::Fixed | Kind::LowestPriority => {
                let mut apic = seat.apic.lock();
                if !apic.is_on() {
                    return;
                }
                apic.accept(message.vector, message.is_level);
            }
            Kind::Nmi => seat.has_nmi.store(true, core::sync::atomic::Ordering::SeqCst),
            Kind::Init if message.is_asserted => seat.reset(),
            Kind::Startup => seat.start(message.vector),
            Kind::Init | Kind::Smi | Kind::External | Kind::Unknown => return,
        }
        seat.wake();
    }

    pub fn deliver(&self, message: Message, sender: Option<u32>) {
        let seats = self.seats.lock();
        let is_meant = |seat: &&(u32, Arc<Seat>)| {
            let is_sender = sender == Some(seat.0);
            seat.1.apic.lock().is_meant(message.audience, is_sender)
        };
        let mut meant = seats.iter().filter(is_meant);
        if message.kind == Kind::LowestPriority {
            let least_busy =
                meant.filter(|seat| seat.1.apic.lock().is_on()).min_by_key(|seat| seat.1.apic.lock().task_priority());
            least_busy.into_iter().for_each(|seat| self.deliver_to(&seat.1, message));
        } else {
            meant.by_ref().for_each(|seat| self.deliver_to(&seat.1, message));
        }
    }

    fn note_old_controller(&self, chips: &Chips) {
        if chips.pics.has_interrupt() {
            self.seats.lock().iter().filter(|seat| seat.0 == 0).for_each(|seat| seat.1.wake());
        }
    }

    pub fn set_line(&self, line: u32, is_high: bool) -> Option<()> {
        let mut chips = self.chips.lock();
        let chips = chips.as_mut()?;
        for at in 0..chips.routes.len() {
            let route = chips.routes[at];
            if route.line != line {
                continue;
            }
            let message = match route.goal {
                Goal::Pic(line) => {
                    chips.pics.set_line(line, is_high);
                    None
                }
                Goal::IoApic(pin) => chips.io_apic.set_line(pin, is_high),
                Goal::Message(message) => is_high.then_some(message),
            };
            message.into_iter().for_each(|message| self.deliver(message, None));
        }
        self.note_old_controller(chips);
        Some(())
    }

    fn end_level(&self, vector: u8) {
        if let Some(chips) = self.chips.lock().as_mut() {
            chips.io_apic.end(vector).for_each(|message| self.deliver(message, None));
        }
    }

    pub fn run_timers_until_next(&self, seat: &Seat, number: u32) -> Option<u64> {
        let now = timer::ns();
        let own = {
            let mut apic = seat.apic.lock();
            apic.tick(now);
            apic.next_tick()
        };
        if number != 0 {
            return own;
        }
        let (has_ticked, next) = {
            let mut chips = self.chips.lock();
            let Some(pit) = chips.as_mut().and_then(|chips| chips.pit.as_mut()) else { return own };
            (pit.tick(now), pit.next_tick())
        };
        if has_ticked {
            self.set_line(TIMER_LINE, true);
            self.set_line(TIMER_LINE, false);
        }
        own.into_iter().chain(next).min()
    }

    pub fn read_chip(&self, seat: &Seat, apic_base: u64, address: u64) -> Option<u32> {
        if address & APIC_PAGE == apic_base & APIC_PAGE && apic_base & APIC_IS_ON != 0 {
            return Some(seat.apic.lock().read(address & 0xFF0, timer::ns()));
        }
        let offset = address.checked_sub(ADDRESS).filter(|offset| *offset < 0x100)?;
        Some(self.chips.lock().as_ref()?.io_apic.read(offset))
    }

    pub fn write_chip(&self, seat: &Seat, number: u32, apic_base: u64, address: u64, value: u32) -> Option<()> {
        if address & APIC_PAGE == apic_base & APIC_PAGE && apic_base & APIC_IS_ON != 0 {
            let effect = seat.apic.lock().write(address & 0xFF0, value, timer::ns());
            match effect {
                Effect::Nothing => {}
                Effect::Send(message) => self.deliver(message, Some(number)),
                Effect::Ended { vector } => self.end_level(vector),
            }
            return Some(());
        }
        let offset = address.checked_sub(ADDRESS).filter(|offset| *offset < 0x100)?;
        let mut chips = self.chips.lock();
        let message = chips.as_mut()?.io_apic.write(offset, value);
        message.into_iter().for_each(|message| self.deliver(message, None));
        Some(())
    }

    pub fn read_port(&self, port: u16) -> Option<u8> {
        let mut chips = self.chips.lock();
        let chips = chips.as_mut()?;
        chips.pics.read(port).or_else(|| chips.pit.as_mut()?.read(port, timer::ns()))
    }

    pub fn write_port(&self, port: u16, value: u8) -> Option<()> {
        let mut chips = self.chips.lock();
        let chips = chips.as_mut()?;
        let is_known =
            chips.pics.write(port, value) || chips.pit.as_mut().is_some_and(|pit| pit.write(port, value, timer::ns()));
        self.note_old_controller(chips);
        is_known.then_some(())
    }

    fn has_old_interrupt(&self, seat: &Seat, number: u32) -> bool {
        // The lock of the chips comes before that of an APIC everywhere, so this one is over by then.
        let lets_through = number == 0 && seat.apic.lock().lets_old_controller_through();
        lets_through && self.chips.lock().as_ref().is_some_and(|chips| chips.pics.has_interrupt())
    }

    pub fn has_interrupt(&self, seat: &Seat, number: u32) -> bool {
        self.has_old_interrupt(seat, number) || seat.apic.lock().next_interrupt().is_some()
    }

    pub fn take_interrupt(&self, seat: &Seat, number: u32) -> Option<u8> {
        if self.has_old_interrupt(seat, number) {
            return self.chips.lock().as_mut().map(|chips| chips.pics.acknowledge());
        }
        let mut apic = seat.apic.lock();
        let vector = apic.next_interrupt()?;
        apic.start_service(vector);
        Some(vector)
    }

    pub fn send_from_device(&self, address: u64, data: u32) {
        self.deliver(Message::from_device(address, data), None);
    }
}
