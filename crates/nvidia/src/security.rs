use crate::falcon::Falcon;
use crate::firmware::{Firmware, GRAPHICS_CLUSTER, GRAPHICS_FRONT};
use crate::memory::{BASE, PAGE, VideoMemory, forget_old_pages};
use crate::registers::{Registers, say};

const UNIT: Falcon = Falcon(0x08_7000);
const FRONT: Falcon = Falcon(0x40_9000);
const CLUSTER: Falcon = Falcon(0x41_A000);

const ACKNOWLEDGE: u32 = 0x004;
const EVENTS: u32 = 0x008;
const EVENTS_OFF: u32 = 0x014;
const RESULT: u32 = 0x040;
const INTERFACES: u32 = 0x048;
const CONTEXT: u32 = 0x054;
const CONTEXT_REQUEST: u32 = 0x058;
const CONTROL: u32 = 0x100;
const ENTRY: u32 = 0x104;
const SIZES: u32 = 0x108;
const STATE: u32 = 0x10C;
const CONTEXT_STATE: u32 = 0x0DC;
const FUSES: u32 = 0x408;
const IS_DEBUG_CARD: u32 = 1 << 20;
const HAS_STOPPED: u32 = 1 << 4;
const HAS_MESSAGE: u32 = 1 << 6;
const HAS_CONTEXT: u32 = 1 << 3;

const ENGINES: u32 = 0x00_0200;
const GRAPHICS_ENGINE: u32 = 1 << 12;
const SECURITY_ENGINE: u32 = 1 << 14;
const PROTECTED_REGION: u32 = 0x10_0CD4;
const LAST_PROTECTED_BLOCK: u32 = 0x2_0000;

const CONTEXT_PLACE: u32 = BASE + 0x2_0000;
const LOADER_ADDRESS: u32 = 0x4_0000;
const NOT_WRITTEN: u32 = 0xCAFE_BEEF;
const MOST_MS: u32 = 2000;

fn disable(registers: &mut Registers) {
    UNIT.silence(registers);
    registers.change(ENGINES, SECURITY_ENGINE, 0);
    registers.read(ENGINES);
    UNIT.reset(registers);
}

fn enable(registers: &mut Registers) {
    let was_reset = UNIT.reset(registers);
    registers.change(ENGINES, 0, SECURITY_ENGINE);
    registers.read(ENGINES);
    let is_scrubbed = UNIT.is_scrubbed(registers);
    UNIT.tell_identity(registers);
    if !(was_reset && is_scrubbed) {
        say!(registers, "the security unit does not finish clearing its memory");
    }
}

fn context_state(registers: &mut Registers) -> u32 {
    UNIT.read(registers, CONTEXT_STATE) >> 12 & 7
}

fn use_page_tables(registers: &mut Registers) {
    const IS_LOADED: u32 = 5;
    const BIND_MS: u32 = 10;
    UNIT.change(registers, INTERFACES, 1, 1);
    UNIT.change(registers, 0x604, 7, 0);
    UNIT.write(registers, CONTEXT, 1 << 30 | CONTEXT_PLACE >> 12);
    UNIT.change(registers, 0x090, 0x1_0000, 0x1_0000);
    UNIT.change(registers, 0x0A4, 8, 8);
    let is_loaded = registers.poll(BIND_MS, |registers| {
        UNIT.read(registers, EVENTS) & HAS_CONTEXT != 0 && context_state(registers) == IS_LOADED
    });
    UNIT.change(registers, ACKNOWLEDGE, HAS_CONTEXT, HAS_CONTEXT);
    UNIT.change(registers, CONTEXT_REQUEST, 2, 2);
    let is_idle = registers.poll(BIND_MS, |registers| context_state(registers) == 0);
    if !(is_loaded && is_idle) {
        say!(registers, "the security unit does not take the page tables");
    }
}

fn protected_region(registers: &mut Registers) -> (u32, u32) {
    let [start, last] = [2, 3].map(|edge| {
        registers.write(PROTECTED_REGION, edge);
        (registers.read(PROTECTED_REGION) & !0xFF) << 8
    });
    (start, last.wrapping_add(LAST_PROTECTED_BLOCK))
}

/// The memory controller shows which region it protects. Only the signed loader can set that, so the right region there
/// means that it has run.
fn run_loader(registers: &mut Registers, entry: u32, wanted: (u32, u32)) -> bool {
    UNIT.write(registers, RESULT, NOT_WRITTEN);
    UNIT.write(registers, ENTRY, entry);
    UNIT.write(registers, CONTROL, 2);
    let has_stopped = registers.poll(MOST_MS, |registers| UNIT.read(registers, CONTROL) & HAS_STOPPED != 0);
    let result = UNIT.read(registers, RESULT);
    UNIT.change(registers, ACKNOWLEDGE, u32::MAX, HAS_STOPPED);
    let region = protected_region(registers);
    let has_worked = has_stopped && result == 0 && region == wanted;
    let (start, end) = region;
    if has_worked {
        say!(registers, "the signed loader has checked the firmware and protected {start:#x}..{end:#x}");
    } else {
        say!(
            registers,
            "the signed loader failed: ended {has_stopped}, result {result:#x}, protected {start:#x}..{end:#x}"
        );
    }
    has_worked
}

pub fn load(registers: &mut Registers, firmware: Firmware, window: u64) -> bool {
    let Firmware { programs, region, mut loader, boot } = firmware;
    let mut memory = VideoMemory::open(registers);
    if region.write(&mut memory, &programs).is_none() {
        say!(memory.registers, "the sizes in the firmware files do not fit together");
        return false;
    }
    enable(memory.registers);
    loader.sign(UNIT.read(memory.registers, FUSES) & IS_DEBUG_CARD != 0);
    disable(memory.registers);
    enable(memory.registers);
    loader.set_region(&region);
    memory.write_bytes(BASE + LOADER_ADDRESS, &loader.image);
    memory.map_to_same_place(LOADER_ADDRESS, LOADER_ADDRESS + loader.image.len() as u32);
    memory.clear(CONTEXT_PLACE, PAGE);
    memory.write_context(CONTEXT_PLACE, window);
    drop(memory);
    forget_old_pages(registers);
    use_page_tables(registers);
    let code_room = (UNIT.read(registers, SIZES) & 0x1FF) << 8;
    let Some(place) = code_room.checked_sub(boot.code.len() as u32 * 4) else {
        say!(registers, "the security unit has room for {code_room} bytes of code only");
        return false;
    };
    UNIT.load_code(registers, place, &boot.code, boot.tag, false);
    UNIT.load_data(registers, 0, loader.settings(LOADER_ADDRESS));
    run_loader(registers, boot.tag << 8, region.protected())
}

#[derive(Clone, Copy)]
struct Queue {
    head: u32,
    tail: u32,
    start: u32,
    bytes: u32,
}

impl Queue {
    fn read([start, numbers]: [u32; 2], registers: u32) -> Self {
        let head = registers + (numbers >> 16 & 0xFF) * 8;
        Self { head, tail: head + 4, start, bytes: numbers & 0xFFFF }
    }
}

const COMMAND_QUEUES: u32 = 0xA00;
const MESSAGE_QUEUES: u32 = 0xA30;

/// Messages lie in the unit's shared memory from this address on, and in its data memory below it.
const SHARED: u32 = 0x0100_0000;
const MOVES_ON_READ: u32 = 1 << 25;
const MOVES_ON_WRITE: u32 = 1 << 24;

fn open_messages(registers: &mut Registers, at: u32, mode: u32) -> u32 {
    let (place, port) = if at >= SHARED { (0xAC0, 0xAC4) } else { (0x1C0, 0x1C4) };
    UNIT.write(registers, place, mode | (at % SHARED));
    port
}

fn read_message(registers: &mut Registers, at: u32, out: &mut [u32]) {
    let port = open_messages(registers, at, MOVES_ON_READ);
    out.fill_with(|| UNIT.read(registers, port));
}

struct Security {
    commands: Queue,
    messages: Queue,
}

impl Security {
    fn start(registers: &mut Registers) -> Option<Self> {
        const GREETING_BYTES: u32 = 32;
        const GREETING: u32 = 0x01 | GREETING_BYTES << 8;
        UNIT.write(registers, EVENTS_OFF, u32::MAX);
        UNIT.start(registers);
        registers.poll(MOST_MS, |registers| UNIT.read(registers, EVENTS) & HAS_MESSAGE != 0);
        let [tail, head] = [MESSAGE_QUEUES + 4, MESSAGE_QUEUES].map(|register| UNIT.read(registers, register));
        UNIT.write(registers, ACKNOWLEDGE, HAS_MESSAGE);
        if head == tail {
            say!(registers, "the security unit's firmware does not greet");
            return None;
        }
        let mut greeting = [0; GREETING_BYTES as usize / 4];
        read_message(registers, tail, &mut greeting);
        UNIT.write(registers, MESSAGE_QUEUES + 4, tail.wrapping_add(GREETING_BYTES));
        let [first, kind, queues @ .., _, _] = greeting;
        if first & 0xFFFF != GREETING || kind as u8 != 0 {
            say!(registers, "the security unit's firmware greets with an unknown message: {greeting:x?}");
            return None;
        }
        let [a, b, c, d] = queues;
        let queues = [[a, b], [c, d]];
        let queue = |is_wanted: fn(u32) -> bool, registers| {
            queues.into_iter().rfind(|queue| is_wanted(queue[1] >> 24)).map(|queue| Queue::read(queue, registers))
        };
        Some(Self { commands: queue(|id| id == 0, COMMAND_QUEUES)?, messages: queue(|id| id != 0, MESSAGE_QUEUES)? })
    }

    fn answer(&self, registers: &mut Registers) -> Option<[u32; 4]> {
        const ANSWER_MS: u32 = 1000;
        const BYTES: u32 = 16;
        let Queue { head, tail, start, .. } = self.messages;
        let last = UNIT.read(registers, tail);
        registers.poll(ANSWER_MS, |registers| UNIT.read(registers, head) != last).then_some(())?;
        let at = if UNIT.read(registers, head) < last { start } else { last };
        let mut answer = [0; 4];
        read_message(registers, at, &mut answer[..1]);
        if answer[0] >> 8 & 0xFF != BYTES {
            return None;
        }
        read_message(registers, at.wrapping_add(4), &mut answer[1..]);
        UNIT.write(registers, tail, at.wrapping_add(BYTES));
        Some(answer)
    }

    fn load(&self, registers: &mut Registers, program: u32, number: u32) -> bool {
        const GROUP: u32 = 0x08;
        const LOAD: u32 = 0x3;
        const BYTES: u32 = 16;
        const ROOM: u32 = BYTES + 4;
        let at = UNIT.read(registers, self.commands.head);
        let end = self.commands.start.saturating_add(self.commands.bytes);
        if at.saturating_add(ROOM) > end {
            say!(registers, "the security unit's queue is too short for a command");
            return false;
        }
        let port = open_messages(registers, at, MOVES_ON_WRITE);
        for word in [GROUP | BYTES << 8 | LOAD << 16 | number << 24, 0, 0, program] {
            UNIT.write(registers, port, word);
        }
        UNIT.write(registers, self.commands.head, at.wrapping_add(BYTES));
        let answer = self.answer(registers);
        let has_worked = answer.is_some_and(|[first, _, error, loaded]| {
            first & 0xFF == GROUP && first >> 24 == number && error == 0 && loaded == program
        });
        if !has_worked {
            say!(registers, "the security unit did not load program {program}: {answer:x?}");
        }
        has_worked
    }
}

fn start_graphics(registers: &mut Registers) -> Option<u32> {
    const ANSWER: u32 = 0x800;
    const ARGUMENT: u32 = 0x500;
    const METHOD: u32 = 0x504;
    const SET_TIME_LIMIT: u32 = 0x21;
    const TELL_CONTEXT_BYTES: u32 = 0x10;
    FRONT.write(registers, ANSWER, 0);
    CLUSTER.write(registers, STATE, 0);
    FRONT.write(registers, STATE, 0);
    CLUSTER.start(registers);
    FRONT.start(registers);
    registers.wait_for(FRONT.0 + ANSWER, 1, 1, MOST_MS).then_some(())?;
    for (method, argument) in [(SET_TIME_LIMIT, 0x7FFF_FFFF), (TELL_CONTEXT_BYTES, 0)] {
        if method != SET_TIME_LIMIT {
            registers.card.wait(core::time::Duration::from_millis(1));
        }
        FRONT.write(registers, ANSWER, 0);
        FRONT.write(registers, ARGUMENT, argument);
        FRONT.write(registers, METHOD, method);
    }
    let mut answer = 0;
    registers.poll(MOST_MS, |registers| {
        answer = FRONT.read(registers, ANSWER);
        answer != 0
    });
    Some(answer).filter(|&answer| answer != 0)
}

pub fn start(registers: &mut Registers) -> bool {
    let Some(security) = Security::start(registers) else { return false };
    registers.change(ENGINES, 0, GRAPHICS_ENGINE);
    registers.read(ENGINES);
    let is_loaded =
        [(GRAPHICS_FRONT, 1), (GRAPHICS_CLUSTER, 2)].map(|(program, number)| security.load(registers, program, number));
    if is_loaded.contains(&false) {
        return false;
    }
    let context_bytes = start_graphics(registers);
    match context_bytes {
        Some(bytes) => say!(registers, "the graphics engine's firmware runs; a context takes {bytes} bytes"),
        None => say!(registers, "the graphics engine's firmware does not answer"),
    }
    context_bytes.is_some()
}
