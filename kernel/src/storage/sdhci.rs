use core::sync::atomic::{Ordering::*, fence};

use disk::{SECTOR, sd};

use super::removable::{self, Removable};
use super::{MOST_AT_ONCE, find_new};
use crate::cpu::{Registers, msi};
use crate::lock::{Lock, TaskLock};
use crate::shared::{Buffer, Shared};
use crate::task::new::Plan;
use crate::task::{self, give_way, sleep_ms};
use crate::timer::{cycles_per_ms, poll, time_limit};
use crate::wait::Waiters;
use crate::{log, pci};

const CLASS: [u8; 3] = [0x08, 0x05, 0x01];
const REGISTERS: u64 = 0x100;

const BLOCK_SIZE: usize = 0x04;
const BLOCK_COUNT: usize = 0x06;
const ARGUMENT: usize = 0x08;
const TRANSFER: usize = 0x0C;
const COMMAND: usize = 0x0E;
const ANSWER: usize = 0x10;
const STATE: usize = 0x24;
const HOST_CONTROL: usize = 0x28;
const POWER: usize = 0x29;
const CLOCK: usize = 0x2C;
const TIMEOUT: usize = 0x2E;
const RESET: usize = 0x2F;
const EVENTS: usize = 0x30;
const EVENTS_SHOWN: usize = 0x34;
const EVENTS_TOLD: usize = 0x38;
const FEATURES: usize = 0x40;
const LIST: usize = 0x58;

const IS_BUSY: u32 = 3;
const IS_INSERTED: u32 = 1 << 16;
const IS_STABLE: u32 = 1 << 17;
const MAY_WRITE: u32 = 1 << 19;

const COMMAND_DONE: u32 = 1 << 0;
const TRANSFER_DONE: u32 = 1 << 1;
const CARD_CAME: u32 = 1 << 6;
const CARD_WENT: u32 = 1 << 7;
const HAS_FAILED: u32 = 0xFFFF << 15;
const ALL_EVENTS: u32 = COMMAND_DONE | TRANSFER_DONE | CARD_CAME | CARD_WENT | HAS_FAILED;

const RESET_ALL: u8 = 1 << 0;
const RESET_LINES: u8 = 1 << 1 | 1 << 2;
const WITH_3_3_VOLTS: u8 = 7 << 1 | 1;
const HAS_3_3_VOLTS: u32 = 1 << 24;
const HAS_LISTS: u32 = 1 << 19;
const HAS_HIGH_SPEED: u32 = 1 << 21;
const FOUR_WIRES: u8 = 1 << 1;
const HIGH_SPEED: u8 = 1 << 2;
const USES_LIST: u8 = 2 << 3;
const LONGEST_TIMEOUT: u8 = 0x0E;

const CLOCK_RUNS: u16 = 1 << 0;
const CLOCK_IS_STABLE: u16 = 1 << 1;
const CLOCK_TO_CARD: u16 = 1 << 2;

const WITH_MEMORY: u16 = 1 << 0;
const COUNTS_BLOCKS: u16 = 1 << 1;
const STOPS_BY_ITSELF: u16 = 1 << 2;
const FROM_CARD: u16 = 1 << 4;
const MANY_BLOCKS: u16 = 1 << 5;

const LIST_ENTRY: usize = 8;
const MOST_IN_ENTRY: usize = 0x8000;
const IS_VALID: u16 = 1 << 0;
const IS_LAST: u16 = 1 << 1;
const MOVES_DATA: u16 = 2 << 4;

const MOST_MS: u64 = 2000;
const STACK_SIZE: u64 = 128 * 1024;
const TO_FIND_HZ: u32 = 400_000;
const USUAL_HZ: u32 = 25_000_000;
const FAST_HZ: u32 = 50_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    None = 0,
    Long = 0x09,
    /// Without a checksum and the number of the command.
    Plain = 0x02,
    Short = 0x1A,
    ShortAndBusy = 0x1B,
}

struct Request {
    number: u16,
    argument: u32,
    answer: Answer,
    data: Option<(usize, bool)>,
}

#[derive(Clone, Copy)]
struct Card {
    sectors: u64,
    address: u32,
    counts_sectors: bool,
    may_write: bool,
}

struct Reader {
    registers: Shared,
    list: Buffer,
    data: Buffer,
    base_hz: u32,
    has_high_speed: bool,
    has_interrupts: bool,
}

struct Events {
    registers: Option<Shared>,
    seen: u32,
    waiting: Waiters,
}

const NAMES: [&str; removable::MOST] = ["sd-card", "sd-card1", "sd-card2", "sd-card3"];

static CARDS: Removable<Card, sd::LongAnswer> = Removable::new();
static READER: TaskLock<Option<Reader>> = TaskLock::new(None);
static EVENTS_SEEN: Lock<Events> = Lock::new(Events { registers: None, seen: 0, waiting: Waiters::new() });

impl Request {
    const fn new(number: u16, argument: u32, answer: Answer) -> Self {
        Self { number, argument, answer, data: None }
    }
}

impl Events {
    fn look(&mut self) -> u32 {
        if let Some(registers) = &self.registers {
            let events = registers.read::<u32>(EVENTS) & ALL_EVENTS;
            if events != 0 {
                registers.write(EVENTS, events);
                self.seen |= events;
                self.waiting.wake();
            }
        }
        self.seen
    }
}

unsafe extern "C" fn interrupted(_: *mut Registers) {
    EVENTS_SEEN.lock().look();
}

impl Reader {
    fn find() -> Option<Self> {
        let device = pci::found()
            .iter()
            .find(|found| [found.class_id, found.subclass] == CLASS[..2] && found.prog_if <= CLASS[2])
            .map(pci::of)?;
        device.enable_registers();
        device.let_it_use_memory();
        let start = device.memory(0)?;
        // SAFETY: the device says its registers are here, and it only gets the addresses of its own buffers.
        let open = || unsafe { Shared::registers(start..start + REGISTERS) };
        let (registers, for_events) = (open(), open());
        let features: u32 = registers.read(FEATURES);
        let (list, data) = (Buffer::new(crate::memory::PAGE as usize)?, Buffer::new(MOST_AT_ONCE * SECTOR)?);
        if features & HAS_LISTS == 0 || features & HAS_3_3_VOLTS == 0 {
            log!("[sd] the reader has no lists for its transfers, or no 3.3 V (features {features:#x})");
            return None;
        }
        if !list.is_below_4_gib() || !data.is_below_4_gib() {
            log!("[sd] no memory below 4 GiB");
            return None;
        }
        registers.write(RESET, RESET_ALL);
        poll(MOST_MS, || (registers.read::<u8>(RESET) & RESET_ALL == 0).then_some(()))?;
        registers.write(EVENTS_SHOWN, ALL_EVENTS);
        let has_interrupts = msi::connect_only(device, Some(interrupted)).is_some();
        *EVENTS_SEEN.lock() = Events { registers: Some(for_events), seen: 0, waiting: Waiters::new() };
        registers.write(EVENTS_TOLD, if has_interrupts { ALL_EVENTS } else { 0 });
        let base_hz = (features >> 8 & 0xFF) * 1_000_000;
        log!(
            "[ ok ] SD card reader: {} MHz, {}",
            base_hz / 1_000_000,
            if has_interrupts { "by message" } else { "asked" }
        );
        Some(Self {
            registers,
            list,
            data,
            base_hz: base_hz.max(1_000_000),
            has_high_speed: features & HAS_HIGH_SPEED != 0,
            has_interrupts,
        })
    }

    fn has_card(&self) -> bool {
        self.registers.read::<u32>(STATE) & (IS_INSERTED | IS_STABLE) == IS_INSERTED | IS_STABLE
    }

    fn wait_for(&self, wanted: u32) -> Option<()> {
        let is_over = time_limit(MOST_MS, cycles_per_ms());
        loop {
            let is_late = is_over();
            {
                let mut events = EVENTS_SEEN.lock();
                let seen = events.look();
                if seen & (HAS_FAILED | CARD_WENT) != 0 || seen & wanted != 0 || is_late {
                    events.waiting.leave();
                    events.seen &= !wanted;
                    return (seen & (HAS_FAILED | CARD_WENT) == 0 && seen & wanted != 0).then_some(());
                }
                events.waiting.join();
            }
            if self.has_interrupts { task::sleep_until_woken(MOST_MS) } else { give_way() }
        }
    }

    fn set_clock(&self, hz: u32) -> Option<()> {
        let half = self.base_hz.div_ceil(hz * 2);
        let divisor = if self.base_hz <= hz { 0 } else { half.min(1023) };
        self.registers.write(CLOCK, 0u16);
        let setting = (divisor as u16 & 0xFF) << 8 | (divisor as u16 >> 8 & 3) << 6 | CLOCK_RUNS;
        self.registers.write(CLOCK, setting);
        poll(MOST_MS, || (self.registers.read::<u16>(CLOCK) & CLOCK_IS_STABLE != 0).then_some(()))?;
        self.registers.write(CLOCK, setting | CLOCK_TO_CARD);
        Some(())
    }

    fn fill_list(&self, len: usize) {
        for (index, at) in (0..len).step_by(MOST_IN_ENTRY).enumerate() {
            let part = (len - at).min(MOST_IN_ENTRY);
            let last = if at + part == len { IS_LAST } else { 0 };
            self.list.write(index * LIST_ENTRY, IS_VALID | MOVES_DATA | last);
            self.list.write(index * LIST_ENTRY + 2, part as u16);
            self.list.write(index * LIST_ENTRY + 4, self.data.address() as u32 + at as u32);
        }
    }

    fn start_data(&self, len: usize, is_from_card: bool) {
        let (size, blocks) = if len < SECTOR { (len, 1) } else { (SECTOR, len / SECTOR) };
        self.fill_list(len);
        self.registers.write(LIST, self.list.address() as u32);
        self.registers.write(LIST + 4, 0u32);
        self.registers.write(BLOCK_SIZE, size as u16);
        self.registers.write(BLOCK_COUNT, blocks as u16);
        let direction = if is_from_card { FROM_CARD } else { 0 };
        let many = if blocks > 1 { MANY_BLOCKS | STOPS_BY_ITSELF } else { 0 };
        self.registers.write(TRANSFER, WITH_MEMORY | COUNTS_BLOCKS | direction | many);
        fence(Release);
    }

    fn ask(&self, request: &Request) -> Option<u32> {
        const HAS_DATA: u16 = 1 << 5;
        let is_ready = || self.registers.read::<u32>(STATE) & IS_BUSY == 0;
        poll(MOST_MS, || is_ready().then_some(()))?;
        EVENTS_SEEN.lock().seen &= CARD_CAME | CARD_WENT;
        if let Some((len, is_from_card)) = request.data {
            self.start_data(len, is_from_card);
        } else {
            self.registers.write(TRANSFER, 0u16);
        }
        self.registers.write(ARGUMENT, request.argument);
        let data = if request.data.is_some() { HAS_DATA } else { 0 };
        self.registers.write(COMMAND, request.number << 8 | request.answer as u16 | data);
        let has_answer = self.wait_for(COMMAND_DONE);
        let is_done = has_answer.and_then(|()| {
            let waits_for_data = request.data.is_some() || request.answer == Answer::ShortAndBusy;
            if waits_for_data { self.wait_for(TRANSFER_DONE) } else { Some(()) }
        });
        if is_done.is_none() {
            self.registers.write(RESET, RESET_LINES);
            poll(MOST_MS, || (self.registers.read::<u8>(RESET) & RESET_LINES == 0).then_some(()));
            return None;
        }
        Some(self.registers.read(ANSWER))
    }

    fn long_answer(&self) -> sd::LongAnswer {
        core::array::from_fn(|word| self.registers.read(ANSWER + word * 4))
    }

    /// An SD card takes some commands only after this one, and a multimedia card does not know it.
    fn ask_card(&self, address: u32, request: &Request) -> Option<u32> {
        self.ask(&Request::new(55, address, Answer::Short))?;
        self.ask(request)
    }

    fn wait_until_ready(&self, ask: impl Fn() -> Option<u32>) -> Option<u32> {
        const IS_READY: u32 = 1 << 31;
        const MOST_LOOKS: usize = 100;
        (0..MOST_LOOKS).find_map(|look| {
            if look != 0 {
                sleep_ms(10);
            }
            ask().filter(|answer| answer & IS_READY != 0)
        })
    }

    fn open_card(&self) -> Option<(sd::LongAnswer, Card)> {
        const TAKES_3_3_VOLTS: u32 = 0x00FF_8000;
        const KNOWS_LARGE_CARDS: u32 = 1 << 30;
        const ECHO: u32 = 0x1AA;
        let registers = &self.registers;
        registers.write(HOST_CONTROL, USES_LIST);
        registers.write(TIMEOUT, LONGEST_TIMEOUT);
        registers.write(POWER, WITH_3_3_VOLTS);
        sleep_ms(10);
        self.set_clock(TO_FIND_HZ)?;
        sleep_ms(10);
        self.ask(&Request::new(0, 0, Answer::None))?;
        let is_newer = self.ask(&Request::new(8, ECHO, Answer::Short)).is_some_and(|answer| answer & 0xFFF == ECHO);
        let wanted = TAKES_3_3_VOLTS | if is_newer { KNOWS_LARGE_CARDS } else { 0 };
        let is_sd = self.ask_card(0, &Request::new(41, 0, Answer::Plain)).is_some();
        let state = if is_sd {
            self.wait_until_ready(|| self.ask_card(0, &Request::new(41, wanted, Answer::Plain)))?
        } else {
            self.ask(&Request::new(0, 0, Answer::None))?;
            let wanted = TAKES_3_3_VOLTS | KNOWS_LARGE_CARDS;
            self.wait_until_ready(|| self.ask(&Request::new(1, wanted, Answer::Plain)))?
        };
        self.ask(&Request::new(2, 0, Answer::Long))?;
        let identity = self.long_answer();
        const OWN_CHOICE: u32 = 1 << 16;
        let address = if is_sd {
            self.ask(&Request::new(3, 0, Answer::Short))? & 0xFFFF_0000
        } else {
            self.ask(&Request::new(3, OWN_CHOICE, Answer::Short))?;
            OWN_CHOICE
        };
        self.ask(&Request::new(9, address, Answer::Long))?;
        let mut sectors = sd::sectors(&self.long_answer(), !is_sd)?;
        self.ask(&Request::new(7, address, Answer::ShortAndBusy))?;
        self.set_clock(USUAL_HZ)?;
        let counts_sectors = state & KNOWS_LARGE_CARDS != 0;
        self.ask(&Request::new(16, SECTOR as u32, Answer::Short))?;
        if is_sd {
            self.use_four_wires(address)?;
        } else if counts_sectors {
            let extended = self.read_register(8, 0, Answer::Short)?;
            sectors = sd::sectors_of_large(&extended)?;
        }
        let may_write = self.registers.read::<u32>(STATE) & MAY_WRITE != 0;
        Some((identity, Card { sectors, address, counts_sectors, may_write }))
    }

    fn read_register<const LEN: usize>(&self, number: u16, argument: u32, answer: Answer) -> Option<[u8; LEN]> {
        self.ask(&Request { data: Some((LEN, true)), ..Request::new(number, argument, answer) })?;
        let mut register = [0; LEN];
        self.data.copy_to(0, &mut register);
        Some(register)
    }

    /// A card with high speed says so in the 16th byte of what it answers, and in the low half of the 17th what it took.
    fn use_four_wires(&self, address: u32) -> Option<()> {
        const FOUR: u32 = 2;
        const SWITCH_TO_HIGH_SPEED: u32 = 0x80FF_FFF1;
        self.ask_card(address, &Request::new(6, FOUR, Answer::Short))?;
        self.registers.write(HOST_CONTROL, USES_LIST | FOUR_WIRES);
        if !self.has_high_speed {
            return Some(());
        }
        let switched = self.read_register::<64>(6, SWITCH_TO_HIGH_SPEED, Answer::Short);
        if switched.is_some_and(|state| state[16] & 0xF == 1) {
            self.registers.write(HOST_CONTROL, USES_LIST | FOUR_WIRES | HIGH_SPEED);
            self.set_clock(FAST_HZ)?;
        }
        Some(())
    }

    fn move_sectors(&self, card: &Card, first: u64, len: usize, is_from_card: bool) -> Option<()> {
        let place = if card.counts_sectors { first } else { first * SECTOR as u64 };
        let number = match (is_from_card, len > SECTOR) {
            (true, false) => 17,
            (true, true) => 18,
            (false, false) => 24,
            (false, true) => 25,
        };
        let request = Request::new(number, u32::try_from(place).ok()?, Answer::Short);
        self.ask(&Request { data: Some((len, is_from_card)), ..request })?;
        if !is_from_card {
            self.wait_until_written(card.address)?;
        }
        Some(())
    }

    /// The card still writes when it has everything.
    fn wait_until_written(&self, address: u32) -> Option<()> {
        const MOST_LOOKS: usize = 100_000;
        const TAKES_DATA: u32 = 1 << 8;
        const RECEIVES_NEXT: u32 = 4;
        (0..MOST_LOOKS).find_map(|look| {
            if look != 0 {
                give_way();
            }
            let state = self.ask(&Request::new(13, address, Answer::Short))?;
            (state & TAKES_DATA != 0 && state >> 9 & 15 == RECEIVES_NEXT).then_some(())
        })
    }
}

fn with_reader<T>(run: impl FnOnce(&Reader) -> Option<T>) -> Option<T> {
    READER.lock().as_ref().and_then(run)
}

fn look_at_slot() {
    let Some((found, has_card)) = with_reader(|reader| {
        let has_changed = core::mem::take(&mut EVENTS_SEEN.lock().seen) & (CARD_CAME | CARD_WENT) != 0;
        let has_card = reader.has_card();
        Some(((has_card && has_changed).then(|| reader.open_card()), has_card))
    }) else {
        return;
    };
    if (found.is_some() || !has_card)
        && let Some(index) = CARDS.remove(|_| true)
    {
        log!("[sd] {}: the card is gone", NAMES[index]);
    }
    match found {
        None => {}
        Some(None) => log!("[sd] the card does not answer as a memory card"),
        Some(Some((identity, card))) => {
            let mib = (card.sectors * SECTOR as u64) >> 20;
            let name = sd::name(&identity);
            match CARDS.add(identity, |_| Some(card)) {
                Some(index) => log!(
                    "[ ok ] {}: '{}', {mib} MiB{}",
                    NAMES[index],
                    name.escape_ascii(),
                    if card.may_write { "" } else { ", locked against writing" }
                ),
                None => log!("[sd] there is no room for another card"),
            }
            find_new();
        }
    }
}

/// The contacts touch and part for a moment while a card goes in.
fn serve() {
    const SETTLES_MS: u64 = 200;
    const LOOK_AGAIN_MS: u64 = 500;
    loop {
        let has_changed = {
            let mut events = EVENTS_SEEN.lock();
            let has_changed = events.look() & (CARD_CAME | CARD_WENT) != 0;
            if has_changed {
                events.waiting.leave()
            } else {
                events.waiting.join()
            }
            has_changed
        };
        if has_changed {
            sleep_ms(SETTLES_MS);
            look_at_slot();
        } else {
            task::sleep_until_woken(LOOK_AGAIN_MS);
        }
    }
}

pub fn start() {
    let Some(reader) = Reader::find() else { return };
    if reader.has_card() {
        EVENTS_SEEN.lock().seen |= CARD_CAME;
    }
    *READER.lock() = Some(reader);
    look_at_slot();
    task::new::spawn(serve, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL });
}

pub fn sectors(index: usize) -> Option<u64> {
    CARDS.look(index, |card| card.sectors)
}

pub fn may_write(index: usize) -> bool {
    CARDS.look(index, |card| card.may_write).unwrap_or(false)
}

pub fn read(index: usize, first: u64, out: &mut [u8]) -> Option<()> {
    CARDS.run(index, |card| {
        with_reader(|reader| {
            for (part, first) in out.chunks_mut(reader.data.len()).zip((first..).step_by(MOST_AT_ONCE)) {
                reader.move_sectors(card, first, part.len(), true)?;
                reader.data.copy_to(0, part);
            }
            Some(())
        })
    })
}

pub fn write(index: usize, first: u64, data: &[u8]) -> Option<()> {
    CARDS.run(index, |card| {
        with_reader(|reader| {
            for (part, first) in data.chunks(reader.data.len()).zip((first..).step_by(MOST_AT_ONCE)) {
                reader.data.copy_from(0, part);
                reader.move_sectors(card, first, part.len(), false)?;
            }
            Some(())
        })
    })
}
