//! Of the graphics processors in Haswell. Linux's driver i915 has the same numbers in its headers.

/// Writes to these change only the bits that the upper half names.
pub const fn set(bits: u32) -> u32 {
    bits << 16 | bits
}

pub const fn clear(bits: u32) -> u32 {
    bits << 16
}

/// The engine sleeps when nobody asks for it, and its registers read as nothing then.
pub const WAKE: u32 = 0xA188;
pub const IS_AWAKE: u32 = 0x13_0044;
pub const WAKE_FOR_KERNEL: u32 = 1;

pub const SLEEP_CONTROL: u32 = 0xA090;
pub const WANTED_FREQUENCY: u32 = 0xA008;
pub const FREQUENCY_BOUNDS: u32 = 0xA014;
pub const FREQUENCY_CONTROL: u32 = 0xA024;
/// For drawing and video alike, with averages of how busy the engine is.
pub const FREQUENCY_IS_CONTROLLED: u32 = 1 << 11 | 2 << 9 | 1 << 8 | 1 << 7 | 2 << 3 | 2;
pub const FREQUENCY_LIMITS: u32 = 0x14_5998;

pub const RESET: u32 = 0x941C;
pub const RESET_ALL: u32 = 1 << 0;
pub const RESET_RENDER: u32 = 1 << 1;

pub const FLUSH_GLOBAL_TABLE: u32 = 0x10_1008;
pub const TABLE_WALKS: u32 = 0x4090;
pub const TABLE_WALKS_USE_CACHE: u32 = 3 << 3;
pub const TABLE_CACHE_LINES: u32 = 0x1_4090;
pub const WHOLE_TABLE_CACHE_LINES: u32 = 3 << 8;
pub const PAGE_FAULT: u32 = 0x4094;

pub const TAIL: u32 = 0x2030;
pub const HEAD: u32 = 0x2034;
pub const START: u32 = 0x2038;
pub const CONTROL: u32 = 0x203C;
pub const CONTROL_IS_VALID: u32 = 1;
pub const HEAD_PLACE: u32 = 0x001F_FFFC;

pub const BAD_INSTRUCTION_ADDRESS: u32 = 0x2064;
pub const BAD_INSTRUCTION: u32 = 0x2068;
pub const UNITS_DONE: u32 = 0x206C;
pub const ADDRESS_NOW: u32 = 0x2074;
pub const STATUS_PAGE: u32 = 0x4080;
pub const INTERRUPTS_IN_STATUS_PAGE: u32 = 0x2098;
pub const MODE: u32 = 0x209C;
pub const STOPS: u32 = 1 << 8;
pub const IS_IDLE: u32 = 1 << 9;
pub const INTERRUPT_MASK: u32 = 0x20A8;
pub const ERRORS: u32 = 0x20B0;
pub const INSTRUCTION_MODE: u32 = 0x20C0;
pub const INVALIDATES_TABLES: u32 = 1 << 9;
pub const FLUSHES: u32 = 1 << 5;
pub const STREAM_OFFSETS: u32 = 0x5280;
pub const TIME: u32 = 0x2358;
pub const TABLES_VALID: u32 = 0x2220;
pub const TABLES: u32 = 0x2228;
pub const GRAPHICS_MODE: u32 = 0x229C;
pub const USES_OWN_TABLES: u32 = 1 << 9;

/// What the manuals ask for before the first command, as pairs of a register and what to write.
pub const SETTINGS: [(u32, u32); 8] = [
    (GRAPHICS_MODE, set(1 << 13 | 1 << 11)),
    (MODE, set(1 << 14)),
    (0x7000, clear(1 << 0 | 1 << 2)),
    (0x7004, set(1 << 6)),
    (0x7008, (1 << 9 | 1 << 7) << 16 | 1 << 9),
    (0xE184, set(1 << 9)),
    (0xB038, 1 << 27),
    (0xE49C, set(1 << 6)),
];
pub const THREADS: u32 = 0x20A0;
pub const COUNTS_VERTICES_TWICE: u32 = 1 << 15;

pub const DISPLAY_INTERRUPT_MASK: u32 = 0x4_4004;
pub const INTERRUPTS_ON: u32 = 0x4_400C;
pub const ALL_INTERRUPTS: u32 = 1 << 31;
pub const ENGINE_INTERRUPT_MASK: u32 = 0x4_4014;
pub const ENGINE_INTERRUPTS: u32 = 0x4_4018;
pub const ENGINE_INTERRUPTS_ON: u32 = 0x4_401C;
pub const END_OF_COMMANDS: u32 = 1;

pub const DISPLAY_CONTROL: u32 = 0x4_5000;
pub const DISPLAY_SWIZZLES: u32 = 1 << 13;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_masked_write_names_its_bits() {
        assert_eq!((set(USES_OWN_TABLES), clear(1)), (0x0200_0200, 0x0001_0000));
    }
}
