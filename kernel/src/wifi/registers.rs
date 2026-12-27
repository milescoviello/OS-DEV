use crate::shared::Shared;
use crate::timer::poll;

pub const SIZE: u64 = 0x2000;

pub const CONFIG: usize = 0x000;
pub const PROCESSOR_KIND: u32 = 0xF | 1 << 8 | 1 << 9;
pub const RADIO_KIND: u32 = 0x3F << 10;
pub const RADIO_KIND_SHIFT: u32 = 10;
pub const WAKES_LINK: u32 = 1 << 19;
pub const IS_OURS: u32 = 1 << 22;
pub const ASK_FOR_CARD: u32 = 1 << 27;
pub const ENABLES_WAKING: u32 = 1 << 28;

pub const INTERRUPT_DELAY: usize = 0x004;
pub const OLD_INTERRUPT_MODE: u32 = 1 << 31;
pub const USUAL_DELAY: u32 = 0x40;
pub const CAUSE: usize = 0x008;
pub const SOFTWARE_ERROR: u32 = 1 << 25;
pub const HARDWARE_ERROR: u32 = 1 << 29;
pub const HAS_STARTED: u32 = 1 << 0;
pub const HAS_WOKEN: u32 = 1 << 1;
pub const HAS_ANSWER: u32 = 1 << 3;
pub const HAS_SENT: u32 = 1 << 27;
pub const HAS_RECEIVED: u32 = 1 << 31;
pub const INTERRUPTS: usize = 0x00C;
pub const COPY_CAUSE: usize = 0x010;
pub const HAS_COPIED: u32 = 0b11;
pub const HAS_COPIED_RECEIVED: u32 = 0b11 << 16 | 1 << 30;

pub const RESET: usize = 0x020;
pub const RESETS: u32 = 1 << 7;
pub const HAS_STOPPED_COPYING: u32 = 1 << 8;
pub const STOPS_COPYING: u32 = 1 << 9;
pub const POWER: usize = 0x024;
pub const HAS_CLOCK: u32 = 1 << 0;
pub const IS_POWERED: u32 = 1 << 2;
pub const STAYS_AWAKE: u32 = 1 << 3;
pub const FALLS_ASLEEP: u32 = 1 << 4;
pub const RADIO_IS_ALLOWED: u32 = 1 << 27;
pub const REVISION: usize = 0x028;
pub const LINK: usize = 0x03C;
pub const HAS_LINK_SLEEP: u32 = 1 << 1;
pub const CLEAR_DRIVER_STATE: usize = 0x05C;
pub const RADIO_IS_OFF: u32 = 1 << 1;
pub const COMMANDS_ARE_BLOCKED: u32 = 1 << 2;
pub const MAILBOX: usize = 0x088;
pub const DRIVER_IS_THERE: u32 = 1 << 5;
pub const SHADOW: usize = 0x0A8;
pub const SHADOWS_ALL: u32 = 0x800F_FFFF;
pub const LINK_FIXES: usize = 0x100;
pub const NO_LINK_SLEEP_WAIT: u32 = 1 << 23;
pub const NO_LINK_SLEEP_TIMER: u32 = 1 << 29;
pub const COPY_LIMIT: usize = 0x240;
pub const MOST_COPY_LIMIT: u32 = 0xFFFF_0000;
pub const LINK_POWER: usize = 0x250;
pub const LINK_STAYS_ON: u32 = 1 << 31;

const MEMORY_READ_ADDRESS: usize = 0x40C;
const MEMORY_WRITE_ADDRESS: usize = 0x410;
const MEMORY_WRITE: usize = 0x418;
const MEMORY_READ: usize = 0x41C;
const INTERNAL_WRITE_ADDRESS: usize = 0x444;
const INTERNAL_READ_ADDRESS: usize = 0x448;
const INTERNAL_WRITE: usize = 0x44C;
const INTERNAL_READ: usize = 0x450;
pub const NEXT_TO_SEND: usize = 0x460;

pub const CLOCKS_ON: u32 = 0x3004;
pub const CLOCKS_OFF: u32 = 0x3008;
pub const COPY_CLOCK: u32 = 1 << 9;
pub const POWER_SOURCE: u32 = 0x300C;
pub const SOURCE_MASK: u32 = 3 << 24;
pub const NO_EARLY_POWER_RESET: u32 = 1 << 22;
pub const LINK_STATE: u32 = 0x3010;
pub const NO_DEEP_LINK_SLEEP: u32 = 1 << 11;
pub const RADIO_SWITCH_CAUSE: u32 = 0x301C;
pub const RADIO_WAS_SWITCHED: u32 = 1 << 28;
pub const OSCILLATOR: u32 = 0xA0_4068;
pub const OSCILLATOR_STAYS_ON: u32 = 1 << 3;

pub struct Registers(Shared);

impl Registers {
    /// # Safety
    /// The card's registers start at `start`, and it only gets addresses of memory that it may use.
    pub unsafe fn new(start: u64) -> Self {
        // SAFETY: passed on to the caller.
        Self(unsafe { Shared::registers(start..start + SIZE) })
    }

    pub fn read(&self, register: usize) -> u32 {
        self.0.read(register)
    }

    pub fn write(&self, register: usize, value: u32) {
        self.0.write(register, value);
    }

    pub fn set(&self, register: usize, bits: u32) {
        self.write(register, self.read(register) | bits);
    }

    pub fn clear(&self, register: usize, bits: u32) {
        self.write(register, self.read(register) & !bits);
    }

    pub fn wait_for(&self, register: usize, mask: u32, value: u32, most_ms: u64) -> Option<()> {
        poll(most_ms, || (self.read(register) & mask == value).then_some(()))
    }

    /// The rest of this block only works while the card is awake.
    pub fn keep_awake(&self) -> Option<()> {
        self.set(POWER, STAYS_AWAKE);
        self.wait_for(POWER, HAS_CLOCK | FALLS_ASLEEP, HAS_CLOCK, 150)
    }

    pub fn read_internal(&self, address: u32) -> u32 {
        self.write(INTERNAL_READ_ADDRESS, address & 0xF_FFFF | WHOLE_WORD);
        self.read(INTERNAL_READ)
    }

    pub fn write_internal(&self, address: u32, value: u32) {
        self.write(INTERNAL_WRITE_ADDRESS, address & 0xF_FFFF | WHOLE_WORD);
        self.write(INTERNAL_WRITE, value);
    }

    pub fn set_internal(&self, address: u32, bits: u32) {
        self.write_internal(address, self.read_internal(address) | bits);
    }

    pub fn clear_internal(&self, address: u32, bits: u32) {
        self.write_internal(address, self.read_internal(address) & !bits);
    }

    pub fn read_memory(&self, address: u32, out: &mut [u32]) {
        self.write(MEMORY_READ_ADDRESS, address);
        out.iter_mut().for_each(|word| *word = self.read(MEMORY_READ));
    }

    pub fn write_memory(&self, address: u32, words: impl Iterator<Item = u32>) {
        self.write(MEMORY_WRITE_ADDRESS, address);
        words.for_each(|word| self.write(MEMORY_WRITE, word));
    }
}

const WHOLE_WORD: u32 = 3 << 24;
