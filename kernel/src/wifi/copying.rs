//! The part of the card that copies between its memory and that of the machine.

pub const KEEP_WARM: usize = 0x197C;
const RINGS: usize = 0x19D0;

pub const RECEIVE_STATUS_ADDRESS: usize = 0x1BC0;
pub const RECEIVE_RING_ADDRESS: usize = 0x1BC4;
pub const RECEIVE_FREE: usize = 0x1BC8;
pub const RECEIVE_READ: usize = 0x1BCC;
pub const RECEIVE_CONFIG: usize = 0x1C00;
pub const RECEIVE_WRITTEN: usize = 0x1C08;
pub const RECEIVE_FLUSH: usize = 0x1C10;
pub const RECEIVES: u32 = 1 << 31;
pub const IGNORES_EMPTY: u32 = 1 << 2;
pub const TELLS_MACHINE: u32 = 1 << 12;
pub const WAITS_FOR_MORE: u32 = 0x11 << 4;
pub const RING_OF_256: u32 = 8 << 20;
pub const RECEIVE_STATE: usize = 0x1C44;
pub const RECEIVER_IS_IDLE: u32 = 1 << 24;

pub const CHANNELS: usize = 8;
pub const LOAD_CHANNEL: usize = 9;
pub const LOAD_TO: usize = 0x19C8;
const LOAD_FROM: usize = 0x1900;
const SEND_CONFIG: usize = 0x1D00;
pub const SENDS: u32 = 1 << 31;
pub const HAS_CREDIT: u32 = 1 << 3;
pub const REPORTS_END: u32 = 1 << 20;
pub const SEND_FIXES: usize = 0x1E98;
pub const TRIES_AGAIN: u32 = 1 << 1;
pub const SEND_STATE: usize = 0x1EB0;

pub const fn ring_address(queue: usize) -> usize {
    RINGS + 4 * queue
}

pub const fn send_config(channel: usize) -> usize {
    SEND_CONFIG + 0x20 * channel
}

pub const fn send_buffers(channel: usize) -> usize {
    send_config(channel) + 8
}

pub const fn load_from(channel: usize) -> [usize; 2] {
    [LOAD_FROM + 8 * channel, LOAD_FROM + 8 * channel + 4]
}

pub const SCHEDULER: u32 = 0xA0_2C00;
pub const SCHEDULER_TABLE: u32 = SCHEDULER + 0x08;
pub const SCHEDULER_CHANNELS: u32 = SCHEDULER + 0x10;
pub const SCHEDULER_CONTROL: u32 = SCHEDULER + 0x1A8;
pub const HAS_31_QUEUES: u32 = 1 << 0;
pub const STARTS_BY_ITSELF: u32 = 1 << 18;
pub const SCHEDULER_CHAINS: u32 = SCHEDULER + 0x244;
pub const SCHEDULER_GROUPS: u32 = SCHEDULER + 0x248;
pub const SCHEDULER_ENABLED: u32 = SCHEDULER + 0x254;

pub const fn queue_read(queue: u32) -> u32 {
    SCHEDULER + 0x68 + 4 * queue
}

pub const fn queue_state(queue: u32) -> u32 {
    SCHEDULER + 0x10C + 4 * queue
}

pub const QUEUE_CHANGES_STATE: u32 = 1 << 19;
pub const QUEUE_IS_ACTIVE: u32 = 1 << 3;
pub const QUEUE_HAS_WINDOW: u32 = 1 << 4;
pub const QUEUE_CHANGES_ALL: u32 = 0x017F_0000;
pub const CONTEXTS: u32 = 0x600;
pub const END_OF_CONTEXTS: u32 = 0x808;
