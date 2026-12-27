use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use usb::Data;
use usb::descriptor::{Configuration, Endpoint, Transfer};
use usb::hub::Speed;
use usb::request::{self, Setup};

use super::ports::{Facts, facts_of};
use super::ring::{Event, Kind};
use super::slot::{Handle, Reader, context_of, control, is_connected, open, put_back};
use super::{COMMANDS, with};
use crate::lock::{Lock, TaskLock};
use crate::memory::PAGE;
use crate::shared::Buffer;
use crate::{task, timer};

const DEVICE_LEN: usize = 18;
const BLOCK: usize = 4 * PAGE as usize;
pub const LARGEST: usize = 16 * BLOCK;
const MOST_REQUESTS: usize = 64;
const MOST_SPARE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    IsGone,
    IsBusy,
    NotThere,
    Wrong,
    NoMemory,
    Stalled,
    Failed,
    TryAgain,
    TooLate,
    Discarded,
}

pub type Result<T> = core::result::Result<T, Refused>;

struct Claim {
    handle: Handle,
    interface: u8,
    alternative: u8,
    owner: u64,
}

pub struct Device {
    id: u64,
    handle: Handle,
    pub speed: Speed,
    pub number: u8,
    is_used: bool,
    pub descriptors: Vec<u8>,
    turn: TaskLock<()>,
}

struct Request {
    owner: u64,
    mark: u64,
    slot: u8,
    context: usize,
    packet: usize,
    is_input: bool,
    len: usize,
    blocks: Vec<Buffer>,
    places: Vec<u64>,
    done: Option<(u64, Result<usize>)>,
    is_held: bool,
}

pub struct Done {
    pub mark: u64,
    pub result: Result<usize>,
    request: Request,
}

static CLAIMS: Lock<Vec<Claim>> = Lock::new(Vec::new());
static REQUESTS: Lock<Vec<Request>> = Lock::new(Vec::new());
static SPARE: Lock<Vec<Buffer>> = Lock::new(Vec::new());

fn next_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

fn blocks_for(len: usize) -> Result<Vec<Buffer>> {
    let count = len.div_ceil(BLOCK).max(1);
    let mut blocks = Vec::new();
    blocks.try_reserve_exact(count).map_err(|_| Refused::NoMemory)?;
    for _ in 0..count {
        let spare = SPARE.lock().pop();
        let Some(block) = spare.or_else(|| Buffer::aligned(BLOCK)) else {
            give_back(blocks);
            return Err(Refused::NoMemory);
        };
        blocks.push(block);
    }
    Ok(blocks)
}

fn give_back(blocks: Vec<Buffer>) {
    let mut spare = SPARE.lock();
    if spare.try_reserve(blocks.len()).is_ok() && spare.len() < MOST_SPARE {
        spare.extend(blocks);
    }
}

impl Request {
    fn is_waiting_at(&self, slot: u8, context: usize) -> bool {
        self.done.is_none() && self.slot == slot && self.context == context
    }

    fn part(&self, index: usize) -> usize {
        (self.len - index * BLOCK).min(BLOCK)
    }

    fn moved(&self, place: usize, missing: usize) -> usize {
        place * BLOCK + self.part(place).saturating_sub(missing)
    }

    fn finish(&mut self, result: Result<usize>) {
        self.done = Some((next_number(), result));
    }

    fn put(&mut self, mut add: impl FnMut(Kind, u64, u32, u32) -> u64) {
        const REPORTS_SHORT: u32 = 1 << 2;
        const GOES_ON: u32 = 1 << 4;
        const REPORTS_END: u32 = 1 << 5;
        const MOST_PACKETS: usize = 31;
        let last = self.blocks.len() - 1;
        self.places.clear();
        for index in 0..=last {
            let (len, left) = (self.part(index), self.len.saturating_sub((index + 1) * BLOCK));
            let packets = left.div_ceil(self.packet.max(1)).min(MOST_PACKETS) as u32;
            let short = if self.is_input { REPORTS_SHORT } else { 0 };
            let end = if index == last { REPORTS_END } else { GOES_ON };
            let address = self.blocks[index].address();
            self.places.push(add(Kind::Data, address, len as u32 | packets << 17, short | end));
        }
    }
}

impl Done {
    pub fn copy_input(&self, mut write: impl FnMut(usize, &[u8]) -> bool) -> bool {
        let Ok(len) = self.result else { return true };
        if !self.request.is_input {
            return true;
        }
        let mut bytes = [0; 512];
        (0..len).step_by(bytes.len()).all(|at| {
            let part = &mut bytes[..(len - at).min(512)];
            self.request.blocks[at / BLOCK].copy_to(at % BLOCK, part);
            write(at, part)
        })
    }
}

impl Drop for Done {
    fn drop(&mut self) {
        give_back(core::mem::take(&mut self.request.blocks));
    }
}

pub fn finish(event: &Event) {
    const STALLED: u32 = 6;
    const STOPPED: core::ops::RangeInclusive<u32> = 26..=28;
    if STOPPED.contains(&event.code) {
        return;
    }
    let mut requests = REQUESTS.lock();
    let mut waiting = requests.iter_mut().filter(|request| request.is_waiting_at(event.slot, event.context));
    let found = waiting.find_map(|request| {
        let place = request.places.iter().position(|&place| place == event.address)?;
        Some((request, place))
    });
    if let Some((request, place)) = found {
        let result = match event.missing() {
            Some(missing) => Ok(request.moved(place, missing)),
            None if event.code == STALLED => Err(Refused::Stalled),
            None => Err(Refused::Failed),
        };
        request.finish(result);
    }
}

pub fn lose(slot: u8) {
    let mut requests = REQUESTS.lock();
    let of_device = requests.iter_mut().filter(|request| request.slot == slot && request.done.is_none());
    of_device.for_each(|request| request.finish(Err(Refused::IsGone)));
}

/// The controller forgets everything at an endpoint at once, so what stays gets in line again.
fn line_up_again(handle: Handle, context: usize) {
    if let Some(commands) = COMMANDS.lock().as_ref() {
        put_back(commands, handle.slot, context);
    }
    with(|host| {
        let mut requests = REQUESTS.lock();
        for request in requests.iter_mut().filter(|request| request.is_waiting_at(handle.slot, context)) {
            host.put_for_program(handle, context, |ring| {
                request.put(|kind, address, status, control| ring.put(kind, address, status, control));
            });
        }
    });
}

impl Device {
    pub fn open(number: u8) -> Option<Self> {
        let Facts { handle, speed, is_used, descriptors } = facts_of(number)?;
        Some(Self { id: next_number(), handle, speed, number, is_used, descriptors, turn: TaskLock::new(()) })
    }

    pub fn is_there(&self) -> bool {
        is_connected(self.handle)
    }

    fn check(&self) -> Result<()> {
        if self.is_there() { Ok(()) } else { Err(Refused::IsGone) }
    }

    fn configuration(&self) -> Result<Configuration<'_>> {
        Configuration::new(self.descriptors.get(DEVICE_LEN..).unwrap_or_default()).ok_or(Refused::Failed)
    }

    pub fn configuration_number(&self) -> Result<u8> {
        Ok(self.configuration()?.value())
    }

    pub fn claim(&self, interface: u8) -> Result<()> {
        self.check()?;
        self.configuration()?.interfaces().find(|own| own.number == interface).ok_or(Refused::NotThere)?;
        let mut claims = CLAIMS.lock();
        let known = claims.iter().find(|claim| claim.handle == self.handle && claim.interface == interface);
        match known {
            Some(claim) if claim.owner == self.id => Ok(()),
            Some(_) => Err(Refused::IsBusy),
            None if self.is_used => Err(Refused::IsBusy),
            None => {
                claims.try_reserve(1).map_err(|_| Refused::NoMemory)?;
                claims.push(Claim { handle: self.handle, interface, alternative: 0, owner: self.id });
                Ok(())
            }
        }
    }

    pub fn owner_of(&self, interface: u8) -> Option<bool> {
        let claims = CLAIMS.lock();
        let claim = claims.iter().find(|claim| claim.handle == self.handle && claim.interface == interface)?;
        Some(claim.owner == self.id)
    }

    pub fn is_used_by_system(&self) -> bool {
        self.is_used
    }

    pub fn release(&self, interface: u8) -> Result<()> {
        let mut claims = CLAIMS.lock();
        let before = claims.len();
        claims.retain(|claim| claim.owner != self.id || claim.interface != interface);
        if claims.len() < before { Ok(()) } else { Err(Refused::Wrong) }
    }

    pub fn control(&self, setup: &Setup, data: Data) -> Result<()> {
        self.check()?;
        let _turn = self.turn.lock();
        control(self.handle, setup, data).ok_or(Refused::Stalled)
    }

    pub fn choose_alternative(&self, interface: u8, alternative: u8) -> Result<()> {
        if self.owner_of(interface) != Some(true) {
            return Err(Refused::Wrong);
        }
        let is_it = |own: &usb::descriptor::Interface| own.number == interface && own.alternative == alternative;
        self.configuration()?.interfaces().find(is_it).ok_or(Refused::Wrong)?;
        self.control(&request::set_interface(interface, alternative), Data::None)?;
        let mut claims = CLAIMS.lock();
        for claim in claims.iter_mut().filter(|claim| claim.owner == self.id && claim.interface == interface) {
            claim.alternative = alternative;
        }
        drop(claims);
        with(|host| host.forget_pipes_of_programs(self.handle));
        Ok(())
    }

    fn find_endpoint(&self, address: u8) -> Result<(Endpoint, Transfer)> {
        let claims = CLAIMS.lock();
        let own = |interface: &usb::descriptor::Interface| {
            claims.iter().any(|claim| {
                claim.owner == self.id
                    && (claim.interface, claim.alternative) == (interface.number, interface.alternative)
            })
        };
        let mut endpoints = self.configuration()?.interfaces().filter(own).flat_map(|interface| interface.endpoints());
        endpoints.find(|(endpoint, _)| endpoint.address() == address).ok_or(Refused::NotThere)
    }

    pub fn claim_for(&self, address: u8) -> Result<()> {
        let is_it = |interface: &usb::descriptor::Interface| {
            interface.alternative == 0 && interface.endpoints().any(|(endpoint, _)| endpoint.address() == address)
        };
        let interface = self.configuration()?.interfaces().find(is_it).ok_or(Refused::NotThere)?;
        if self.owner_of(interface.number).is_some() { Err(Refused::IsBusy) } else { self.claim(interface.number) }
    }

    pub fn submit(&self, address: u8, mark: u64, len: usize, fill: impl Fn(usize, &mut [u8]) -> bool) -> Result<()> {
        self.check()?;
        let (endpoint, transfer) = self.find_endpoint(address)?;
        let context = context_of(&endpoint);
        if len > LARGEST {
            return Err(Refused::NoMemory);
        }
        let _turn = self.turn.lock();
        if with(|host| host.has_pipe_for_programs(self.handle, context)) != Some(true) {
            open(self.handle, &[(endpoint, transfer, Some(Reader::Program))], None).ok_or(Refused::Failed)?;
        }
        let blocks = blocks_for(len)?;
        let (packet, is_input) = (usize::from(endpoint.max_packet), endpoint.is_from_device);
        let mut places = Vec::new();
        places.try_reserve_exact(blocks.len()).map_err(|_| Refused::NoMemory)?;
        let (owner, slot) = (self.id, self.handle.slot);
        let mut request =
            Request { owner, mark, slot, context, packet, is_input, len, blocks, places, done: None, is_held: false };
        if !is_input && !copy_output(&request, fill) {
            give_back(core::mem::take(&mut request.blocks));
            return Err(Refused::Wrong);
        }
        let mut request = Some(request);
        let is_sent = with(|host| {
            let mut requests = REQUESTS.lock();
            if requests.iter().filter(|request| request.owner == self.id).count() >= MOST_REQUESTS
                || requests.try_reserve(1).is_err()
            {
                return Err(Refused::NoMemory);
            }
            host.put_for_program(self.handle, context, |ring| {
                if let Some(mut request) = request.take() {
                    request.put(|kind, address, status, control| ring.put(kind, address, status, control));
                    requests.push(request);
                }
            })
            .ok_or(Refused::IsGone)
        });
        if let Some(request) = request {
            give_back(request.blocks);
        }
        is_sent.unwrap_or(Err(Refused::IsGone))
    }

    pub fn note_done(&self, mark: u64, result: Result<usize>) -> Result<()> {
        let mut requests = REQUESTS.lock();
        requests.try_reserve(1).map_err(|_| Refused::NoMemory)?;
        requests.push(Request {
            owner: self.id,
            mark,
            slot: self.handle.slot,
            context: 0,
            packet: 0,
            is_input: false,
            len: 0,
            blocks: Vec::new(),
            places: Vec::new(),
            done: Some((next_number(), result)),
            is_held: false,
        });
        Ok(())
    }

    pub fn discard(&self, mark: u64) -> Result<()> {
        let context = {
            let mut requests = REQUESTS.lock();
            let is_it =
                |request: &&mut Request| request.owner == self.id && request.mark == mark && request.done.is_none();
            let request = requests.iter_mut().find(is_it).ok_or(Refused::Wrong)?;
            request.finish(Err(Refused::Discarded));
            request.is_held = true;
            request.context
        };
        line_up_again(self.handle, context);
        let mut requests = REQUESTS.lock();
        let own = requests.iter_mut().filter(|request| request.owner == self.id && request.mark == mark);
        own.for_each(|request| request.is_held = false);
        Ok(())
    }

    pub fn has_done(&self) -> bool {
        REQUESTS.lock().iter().any(|request| request.owner == self.id && request.done.is_some())
    }

    fn take_if(&self, is_wanted: impl Fn(&Request) -> bool) -> Option<Done> {
        let mut requests = REQUESTS.lock();
        let done = requests.iter().enumerate();
        let done = done.filter(|(_, request)| request.owner == self.id && !request.is_held && is_wanted(request));
        let (index, _) =
            done.filter_map(|(index, request)| Some((index, request.done.as_ref()?.0))).min_by_key(|(_, at)| *at)?;
        let mut request = requests.remove(index);
        let (_, result) = request.done.take()?;
        Some(Done { mark: request.mark, result, request })
    }

    pub fn take_done(&self) -> Result<Done> {
        self.take_if(|_| true).ok_or(if self.is_there() { Refused::TryAgain } else { Refused::IsGone })
    }

    pub fn wait_for(&self, mark: u64, most_ms: u64, is_interrupted: impl Fn() -> bool) -> Result<Done> {
        const LOOK_AGAIN_MS: u64 = 1;
        let end = timer::ms().saturating_add(if most_ms == 0 { u64::MAX } else { most_ms });
        loop {
            if let Some(done) = self.take_if(|request| request.mark == mark) {
                return Ok(done);
            }
            if timer::ms() >= end || is_interrupted() {
                self.discard(mark)?;
                drop(self.take_if(|request| request.mark == mark));
                return Err(Refused::TooLate);
            }
            task::sleep_ms(LOOK_AGAIN_MS);
        }
    }

    pub fn go_on(&self, address: u8) -> Result<()> {
        let (endpoint, _) = self.find_endpoint(address)?;
        self.control(&request::clear_halt(address), Data::None)?;
        line_up_again(self.handle, context_of(&endpoint));
        Ok(())
    }
}

fn copy_output(request: &Request, fill: impl Fn(usize, &mut [u8]) -> bool) -> bool {
    let mut bytes = [0; 512];
    (0..request.len).step_by(bytes.len()).all(|at| {
        let part = &mut bytes[..(request.len - at).min(512)];
        let is_filled = fill(at, part);
        request.blocks[at / BLOCK].copy_from(at % BLOCK, part);
        is_filled
    })
}

impl Drop for Device {
    fn drop(&mut self) {
        let mut contexts = 0_u32;
        {
            let mut requests = REQUESTS.lock();
            for request in requests.iter_mut().filter(|request| request.owner == self.id && request.done.is_none()) {
                request.finish(Err(Refused::Discarded));
                contexts |= 1 << request.context;
            }
        }
        if self.is_there() {
            (1..32).filter(|context| contexts >> context & 1 != 0).for_each(|context| {
                line_up_again(self.handle, context);
            });
        }
        while let Some(done) = self.take_if(|_| true) {
            drop(done);
        }
        CLAIMS.lock().retain(|claim| claim.owner != self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(len: usize) -> Request {
        let blocks = (0..len.div_ceil(BLOCK).max(1)).map(|_| Buffer::new(BLOCK).unwrap()).collect();
        let (owner, mark, slot, context, packet, is_input) = (1, 2, 3, 4, 512, true);
        Request {
            owner,
            mark,
            slot,
            context,
            packet,
            is_input,
            len,
            blocks,
            places: Vec::new(),
            done: None,
            is_held: false,
        }
    }

    #[test]
    fn a_long_transfer_is_one_chain_of_parts() {
        let mut long = request(2 * BLOCK + 100);
        let mut parts = Vec::new();
        long.put(|_, _, status, control| {
            parts.push((status & 0x1_FFFF, status >> 17, control));
            parts.len() as u64
        });
        assert_eq!(parts, [(BLOCK as u32, 31, 0x14), (BLOCK as u32, 1, 0x14), (100, 0, 0x24)]);
        assert_eq!(long.places, [1, 2, 3]);
        assert_eq!(
            [long.moved(0, 1000), long.moved(1, 0), long.moved(2, 40)],
            [BLOCK - 1000, 2 * BLOCK, 2 * BLOCK + 60]
        );
    }

    #[test]
    fn an_empty_transfer_still_has_a_part() {
        let mut empty = request(0);
        let mut count = 0;
        empty.put(|_, _, status, control| {
            assert_eq!((status, control), (0, 0x24));
            count += 1;
            7
        });
        assert_eq!((count, empty.moved(0, 0)), (1, 0));
    }
}
