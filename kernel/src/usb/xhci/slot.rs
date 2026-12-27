use usb::descriptor::{Endpoint, Transfer};
use usb::hub::{Hub, Speed};
use usb::request::{self, Setup};
use usb::{Data, hub};

use super::super::inputs;
use super::ring::{Event, Kind, Ring};
use super::{COMMANDS, Commands, MOST_MS, Xhci, programs, wait_for, with};
use crate::memory::PAGE;
use crate::shared::Buffer;
use crate::task::sleep_ms;

pub const CONTROL: usize = 1;
const MOST_CONTEXTS: usize = 32;
const SETUP_LEN: u32 = 8;

const REPORTS_SHORT: u32 = 1 << 2;
const REPORTS_END: u32 = 1 << 5;
const DATA_IS_HERE: u32 = 1 << 6;
const FROM_DEVICE: u32 = 1 << 16;

const CONTROL_ENDPOINT: u32 = 4;
const THREE_TRIES: u32 = 3 << 1;
const IS_HUB: u32 = 1 << 26;

const REPORTS_AHEAD: usize = 8;
const REPORT_PLACES: usize = 16;
pub const LARGEST_REPORT: usize = 64;

/// Where a device is. The way through hubs has four bits for each of them, the nearest to the controller first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub port: usize,
    pub way: u32,
    pub depth: u8,
    pub speed: Speed,
    /// The hub and its port that speak for a device that is slower than the hub.
    pub translator: Option<(u8, u8)>,
}

/// The controller gives the number of a device that is gone to the next one, so each has a turn, too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    pub slot: u8,
    turn: u32,
}

#[derive(Clone, Copy)]
pub enum Reader {
    Input,
    Hub,
    Program,
}

struct Pipe {
    ring: Ring,
    waited: u64,
    result: Option<Option<usize>>,
    reader: Option<Reader>,
    reports: Option<Buffer>,
}

pub struct Slot {
    context: Buffer,
    data: Buffer,
    pipes: [Option<Pipe>; MOST_CONTEXTS],
    turn: u32,
    is_used: bool,
    configured: u32,
    last_context: usize,
    place: Place,
}

pub fn context_of(endpoint: &Endpoint) -> usize {
    usize::from(endpoint.number) * 2 + usize::from(endpoint.is_from_device)
}

impl Pipe {
    fn new() -> Option<Self> {
        Some(Self { ring: Ring::new()?, waited: 0, result: None, reader: None, reports: None })
    }

    fn listen(&mut self) {
        let Some(reports) = &self.reports else { return };
        let place = self.ring.next_index() % REPORT_PLACES * LARGEST_REPORT;
        let address = reports.address() + place as u64;
        self.ring.put(Kind::Data, address, LARGEST_REPORT as u32, REPORTS_SHORT | REPORTS_END);
    }

    fn report(&self, event: &Event) -> Option<([u8; LARGEST_REPORT], usize)> {
        let len = LARGEST_REPORT.checked_sub(event.missing()?)?;
        let mut report = [0; LARGEST_REPORT];
        let place = self.ring.index(event.address)? % REPORT_PLACES * LARGEST_REPORT;
        self.reports.as_ref()?.copy_to(place, &mut report[..len]);
        Some((report, len))
    }
}

impl Slot {
    fn new(place: Place) -> Option<Self> {
        let page = || Buffer::new(PAGE as usize);
        Some(Self {
            context: page()?,
            data: page()?,
            pipes: [const { None }; MOST_CONTEXTS],
            turn: 0,
            is_used: false,
            configured: 0,
            last_context: CONTROL,
            place,
        })
    }

    fn pipe(&mut self, context: usize) -> Option<&mut Pipe> {
        self.pipes.get_mut(context)?.as_mut().filter(|_| self.is_used)
    }
}

impl Xhci {
    fn slot(&mut self, handle: Handle) -> Option<&mut Slot> {
        self.slots.get_mut(usize::from(handle.slot))?.as_mut().filter(|slot| slot.is_used && slot.turn == handle.turn)
    }

    pub fn finish_transfer(&mut self, event: &Event) {
        let Some(slot) = self.slots.get_mut(usize::from(event.slot)).and_then(Option::as_mut) else { return };
        let Some(pipe) = slot.pipe(event.context) else { return };
        if matches!(pipe.reader, Some(Reader::Program)) {
            return programs::finish(event);
        }
        let Some(reader) = pipe.reader else {
            let result = event.missing();
            if event.address == pipe.waited || result.is_none() {
                pipe.result = Some(result);
            }
            return;
        };
        let Some((report, len)) = pipe.report(event) else {
            pipe.result = Some(None);
            return;
        };
        pipe.listen();
        self.ring_doorbell(event.slot, event.context);
        match reader {
            Reader::Input => inputs::receive((event.slot, event.context), &report[..len]),
            Reader::Hub => self.changed_hubs |= 1 << (event.slot % 64),
            Reader::Program => {}
        }
    }

    pub fn has_pipe_for_programs(&mut self, handle: Handle, context: usize) -> bool {
        self.slot(handle).is_some_and(|slot| {
            let is_configured = slot.configured >> context & 1 != 0;
            is_configured && slot.pipe(context).is_some_and(|pipe| matches!(pipe.reader, Some(Reader::Program)))
        })
    }

    /// With other settings an endpoint can have packets of another size, so its next use describes it anew.
    pub fn forget_pipes_of_programs(&mut self, handle: Handle) {
        let Some(slot) = self.slot(handle) else { return };
        for pipe in slot.pipes.iter_mut().flatten().filter(|pipe| matches!(pipe.reader, Some(Reader::Program))) {
            pipe.reader = None;
        }
    }

    pub fn put_for_program(&mut self, handle: Handle, context: usize, put: impl FnOnce(&mut Ring)) -> Option<()> {
        put(&mut self.slot(handle)?.pipe(context)?.ring);
        self.ring_doorbell(handle.slot, context);
        Some(())
    }

    fn give_up(&mut self, slot: u8) {
        if let Some(slot) = self.slots.get_mut(usize::from(slot)).and_then(Option::as_mut) {
            slot.is_used = false;
            slot.turn = slot.turn.wrapping_add(1);
        }
        self.waiting.wake();
    }
}

impl Commands {
    fn write_context(&self, host: &Xhci, index: usize, words: &[u32]) {
        words.iter().enumerate().for_each(|(word, &value)| self.input.write(index * host.context + word * 4, value));
    }

    /// The first context says which of the others count, and each of those is one place further than its number.
    fn describe(&self, host: &Xhci, slot: &Slot, used: u32, hub: Option<Hub>) {
        let Place { port, way, speed, translator, .. } = slot.place;
        let (hub_flag, ports, think_time) =
            hub.map_or((0, 0, 0), |hub| (IS_HUB, u32::from(hub.ports) << 24, u32::from(hub.think_time) << 16));
        let (hub_slot, hub_port) = translator.unwrap_or((0, 0));
        self.input.copy_from(0, &[0; PAGE as usize]);
        self.write_context(host, 0, &[used & slot.configured, 1 | used]);
        self.write_context(
            host,
            1,
            &[
                way | (speed as u32) << 20 | hub_flag | (slot.last_context as u32) << 27,
                (port as u32 + 1) << 16 | ports,
                u32::from(hub_slot) | u32::from(hub_port) << 8 | think_time,
            ],
        );
    }

    fn describe_control(&self, host: &Xhci, ring: &Ring, max_packet: u16) {
        self.describe_endpoint(host, CONTROL, [0, CONTROL_ENDPOINT << 3 | u32::from(max_packet) << 16], ring, 8);
    }

    fn describe_endpoint(&self, host: &Xhci, context: usize, [timing, kind]: [u32; 2], ring: &Ring, len: u32) {
        let start = ring.start();
        self.write_context(host, context + 1, &[timing, kind | THREE_TRIES, start as u32, (start >> 32) as u32, len]);
    }

    /// One of the first two commands fails, depending on whether the endpoint halted by itself. Then it moves past what was
    /// given up, so nothing arrives late.
    fn take_back(&self, slot: u8, context: usize) {
        let place = u32::from(slot) << 24 | (context as u32) << 16;
        self.run(Kind::ResetEndpoint, 0, place);
        self.run(Kind::StopEndpoint, 0, place);
        let start = with(|host| {
            let pipe = host.slots.get_mut(usize::from(slot))?.as_mut()?.pipes[context].as_mut()?;
            (pipe.waited, pipe.result) = (0, None);
            Some(pipe.ring.start())
        });
        if let Some(start) = start.flatten() {
            self.run(Kind::SetDequeue, start, place);
        }
    }
}

/// A disk command runs on while the program that asked for it ends, so this waits without looking at signals.
fn transfer(handle: Handle, context: usize, most_ms: u64, put: impl FnOnce(&mut Slot) -> Option<u64>) -> Option<usize> {
    with(|host| {
        let slot = host.slot(handle)?;
        let last = put(slot)?;
        let pipe = slot.pipe(context)?;
        (pipe.waited, pipe.result) = (last, None);
        host.ring_doorbell(handle.slot, context);
        Some(())
    })??;
    let result = wait_for(most_ms, |host| match host.slot(handle) {
        Some(slot) => slot.pipe(context)?.result.take(),
        None => Some(None),
    });
    let moved = result.flatten();
    if moved.is_none()
        && is_connected(handle)
        && let Some(commands) = COMMANDS.lock().as_ref()
    {
        commands.take_back(handle.slot, context);
    }
    moved
}

pub fn control(handle: Handle, setup: &Setup, data: Data) -> Option<()> {
    let (len, is_from_device) = (data.len(), data.is_from_device());
    if len > PAGE as usize {
        return None;
    }
    let kind_of_data = match (len, is_from_device) {
        (0, _) => 0,
        (_, false) => 2 << 16,
        (_, true) => 3 << 16,
    };
    transfer(handle, CONTROL, MOST_MS, |slot| {
        match &data {
            Data::ToDevice(data) => slot.data.copy_from(0, data),
            _ => slot.data.copy_from(0, &[0; PAGE as usize][..len]),
        }
        let address = slot.data.address();
        let ring = &mut slot.pipe(CONTROL)?.ring;
        ring.put(Kind::Setup, u64::from_le_bytes(*setup), SETUP_LEN, DATA_IS_HERE | kind_of_data);
        if len != 0 {
            ring.put(Kind::ControlData, address, len as u32, if is_from_device { FROM_DEVICE } else { 0 });
        }
        let direction = if is_from_device && len != 0 { 0 } else { FROM_DEVICE };
        Some(ring.put(Kind::ControlEnd, 0, 0, direction | REPORTS_END))
    })?;
    if let Data::FromDevice(out) = data {
        with(|host| host.slot(handle).map(|slot| slot.data.copy_to(0, out)))??;
    }
    Some(())
}

pub fn bulk(handle: Handle, endpoint: &Endpoint, address: u64, len: usize) -> Option<usize> {
    let context = context_of(endpoint);
    let missing = transfer(handle, context, MOST_MS, |slot| {
        let ring = &mut slot.pipe(context)?.ring;
        Some(ring.put(Kind::Data, address, len as u32, REPORTS_SHORT | REPORTS_END))
    })?;
    Some(len.saturating_sub(missing))
}

/// The number of the last bit counts eighths of a millisecond.
fn timing(endpoint: &Endpoint, transfer: Transfer, speed: Speed) -> u32 {
    let interval = u32::from(endpoint.interval.max(1));
    let exponent = match (transfer, speed) {
        (Transfer::Bulk, _) => 0,
        (Transfer::Interrupt, Speed::Full | Speed::Low) => (interval * 8).ilog2().clamp(3, 10),
        (Transfer::Interrupt, Speed::High | Speed::Super) => (interval - 1).min(15),
    };
    exponent << 16
}

pub fn open(handle: Handle, endpoints: &[(Endpoint, Transfer, Option<Reader>)], hub: Option<Hub>) -> Option<()> {
    let commands = COMMANDS.lock();
    let commands = commands.as_ref()?;
    for (endpoint, _, reader) in endpoints {
        let context = context_of(endpoint);
        let is_there = with(|host| host.slot(handle).map(|slot| slot.pipes[context].is_some()))??;
        let new = if is_there { None } else { Some(Pipe::new()?) };
        let has_reports = matches!(reader, Some(Reader::Input | Reader::Hub));
        let reports = if has_reports { Some(Buffer::new(REPORT_PLACES * LARGEST_REPORT)?) } else { None };
        with(|host| {
            let slot = host.slot(handle)?;
            slot.last_context = slot.last_context.max(context);
            if new.is_some() {
                slot.pipes[context] = new;
            }
            let pipe = slot.pipes[context].as_mut()?;
            pipe.ring.empty();
            (pipe.waited, pipe.result, pipe.reader) = (0, None, *reader);
            pipe.reports = reports.or(pipe.reports.take());
            Some(())
        })??;
    }
    let used = endpoints.iter().fold(0, |used, (endpoint, ..)| used | 1 << context_of(endpoint));
    let input = with(|host| {
        let slot = host.slots.get(usize::from(handle.slot))?.as_ref()?;
        commands.describe(host, slot, used, hub);
        for (endpoint, transfer, _) in endpoints {
            let context = context_of(endpoint);
            let direction = if endpoint.is_from_device { CONTROL_ENDPOINT } else { 0 };
            let [burst, max_packet] = [endpoint.burst.into(), endpoint.max_packet].map(u32::from);
            let kind = (*transfer as u32 | direction) << 3 | burst << 8 | max_packet << 16;
            let len = if *transfer == Transfer::Interrupt { max_packet | max_packet << 16 } else { max_packet };
            let timing = timing(endpoint, *transfer, slot.place.speed);
            commands.describe_endpoint(host, context, [timing, kind], &slot.pipes[context].as_ref()?.ring, len);
        }
        Some(commands.input.address())
    })??;
    commands.run(Kind::ConfigureEndpoints, input, u32::from(handle.slot) << 24)?;
    with(|host| host.slot(handle).map(|slot| slot.configured |= used))??;
    Some(())
}

pub fn listen(handle: Handle, endpoint: &Endpoint) -> Option<()> {
    let context = context_of(endpoint);
    with(|host| {
        let pipe = host.slot(handle)?.pipe(context)?;
        (0..REPORTS_AHEAD).for_each(|_| pipe.listen());
        host.ring_doorbell(handle.slot, context);
        Some(())
    })?
}

impl Place {
    const fn first_max_packet(self) -> u16 {
        match self.speed {
            Speed::Super => 512,
            Speed::Low => 8,
            Speed::Full | Speed::High => 64,
        }
    }

    /// The controller gives out the numbers itself.
    pub fn attach(self) -> Option<Handle> {
        let commands = COMMANDS.lock();
        let commands = commands.as_ref()?;
        let number = commands.run(Kind::EnableSlot, 0, 0)?.slot;
        let is_there = with(|host| host.slots.get(usize::from(number)).map(Option::is_some))??;
        let new = if is_there { None } else { Some(Slot::new(self)?) };
        let first_pipe = if is_there { None } else { Some(Pipe::new()?) };
        let handle = with(|host| {
            let place = host.slots.get_mut(usize::from(number))?;
            if new.is_some() {
                *place = new;
            }
            let slot = place.as_mut()?;
            if first_pipe.is_some() {
                slot.pipes[CONTROL] = first_pipe;
            }
            (slot.is_used, slot.configured, slot.last_context, slot.place) = (true, 0, CONTROL, self);
            slot.context.copy_from(0, &[0; PAGE as usize]);
            let pipe = slot.pipes[CONTROL].as_mut()?;
            pipe.ring.empty();
            let (address, turn) = (slot.context.address(), slot.turn);
            host.devices.write(usize::from(number) * 8, address);
            let slot = host.slots[usize::from(number)].as_ref()?;
            commands.describe(host, slot, 1 << CONTROL, None);
            commands.describe_control(host, &slot.pipes[CONTROL].as_ref()?.ring, self.first_max_packet());
            Some(Handle { slot: number, turn })
        })??;
        if commands.run(Kind::SetAddress, commands.input.address(), u32::from(number) << 24).is_none() {
            leave_with(commands, handle);
            return None;
        }
        Some(handle)
    }
}

/// A device with full speed says only in its first 8 bytes how long a packet can be.
pub fn learn_max_packet(handle: Handle) -> Option<u16> {
    let mut start = [0; 8];
    control(handle, &request::get_descriptor(request::DEVICE, 8), Data::FromDevice(&mut start))?;
    let place = with(|host| host.slot(handle).map(|slot| slot.place))??;
    let (before, max_packet) = (place.first_max_packet(), u16::from(start[7]));
    if place.speed != Speed::Full || max_packet == before {
        return Some(before);
    }
    let commands = COMMANDS.lock();
    let commands = commands.as_ref()?;
    with(|host| {
        let slot = host.slots.get(usize::from(handle.slot))?.as_ref()?;
        commands.describe(host, slot, 1 << CONTROL, None);
        commands.describe_control(host, &slot.pipes[CONTROL].as_ref()?.ring, max_packet);
        Some(())
    })??;
    commands.run(Kind::ChangeContext, commands.input.address(), u32::from(handle.slot) << 24)?;
    Some(max_packet)
}

pub fn put_back(commands: &Commands, slot: u8, context: usize) {
    commands.take_back(slot, context);
}

pub fn is_connected(handle: Handle) -> bool {
    with(|host| host.slot(handle).is_some()) == Some(true)
}

fn leave_with(commands: &Commands, handle: Handle) {
    with(|host| host.give_up(handle.slot));
    if commands.run(Kind::DisableSlot, 0, u32::from(handle.slot) << 24).is_some() {
        with(|host| host.devices.write(usize::from(handle.slot) * 8, 0u64));
    }
}

pub fn leave(handle: Handle) {
    if let Some(commands) = COMMANDS.lock().as_ref() {
        leave_with(commands, handle);
    }
}

pub fn read_hub(handle: Handle, has_usb_3: bool) -> Option<Hub> {
    let mut descriptor = [0; hub::DESCRIPTOR_LEN];
    control(handle, &hub::get_descriptor(has_usb_3), Data::FromDevice(&mut descriptor))?;
    Hub::new(&descriptor)
}

pub fn settle() {
    const SETTLES_MS: u64 = 10;
    sleep_ms(SETTLES_MS);
}

#[cfg(test)]
pub fn test_handle(slot: u8) -> Handle {
    Handle { slot, turn: 0 }
}
