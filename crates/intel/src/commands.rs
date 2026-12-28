use crate::registers::{INSTRUCTION_MODE, INVALIDATES_TABLES, STREAM_OFFSETS, TABLES, TABLES_VALID, set};

pub const NOTHING: u32 = 0;
pub const END_OF_BATCH: u32 = 0x0A << 23;
const INTERRUPT: u32 = 0x02 << 23;
const SWITCHES: u32 = 0x08 << 23;
const SET_CONTEXT: u32 = 0x18 << 23;
const LOAD_REGISTER: u32 = 0x22 << 23 | 1;
const STORE_REGISTER: u32 = 0x24 << 23 | 1;
const START_BATCH: u32 = 0x31 << 23;
const PIPE_CONTROL: u32 = 0x7A00_0000 | 2;

const IN_GLOBAL_TABLE: u32 = 1 << 22;
const BATCH_IN_OWN_TABLES: u32 = 1 << 8;
const BATCH_WITHOUT_RIGHTS: u32 = 1 << 13;

const FLUSH_DEPTH: u32 = 1 << 0;
const WAIT_FOR_PIXELS: u32 = 1 << 1;
const FORGET_STATE: u32 = 1 << 2;
const FORGET_CONSTANTS: u32 = 1 << 3;
const FORGET_VERTICES: u32 = 1 << 4;
const FLUSH_DATA: u32 = 1 << 5;
const FLUSH_ALL: u32 = 1 << 7;
const FORGET_TEXTURES: u32 = 1 << 10;
const FORGET_INSTRUCTIONS: u32 = 1 << 11;
const FLUSH_PIXELS: u32 = 1 << 12;
const WRITE_NUMBER: u32 = 1 << 14;
const CLEAR_MEDIA_STATE: u32 = 1 << 16;
const FORGET_TABLES: u32 = 1 << 18;
const WAIT_FOR_ALL: u32 = 1 << 20;
const NUMBER_IN_GLOBAL_TABLE: u32 = 1 << 24;

const CONTEXT_IN_GLOBAL_TABLE: u32 = 1 << 8;
const SAVES_STREAMER: u32 = 1 << 3;
const RESTORES_STREAMER: u32 = 1 << 2;
const RESTORES_NOTHING: u32 = 1 << 0;

pub fn finish(address: u32, number: u32) -> [u32; 6] {
    let flags =
        FLUSH_PIXELS | FLUSH_DEPTH | FLUSH_DATA | FLUSH_ALL | WRITE_NUMBER | NUMBER_IN_GLOBAL_TABLE | WAIT_FOR_ALL;
    [PIPE_CONTROL, flags, address, number, INTERRUPT, NOTHING]
}

/// The second command may only come when the pipeline has stopped, which is what the first is for.
pub fn forget(scratch: u32) -> [u32; 8] {
    let flags = FORGET_TABLES
        | FORGET_INSTRUCTIONS
        | FORGET_TEXTURES
        | FORGET_VERTICES
        | FORGET_CONSTANTS
        | FORGET_STATE
        | CLEAR_MEDIA_STATE
        | WRITE_NUMBER
        | NUMBER_IN_GLOBAL_TABLE
        | WAIT_FOR_ALL;
    [PIPE_CONTROL, WAIT_FOR_ALL | WAIT_FOR_PIXELS, 0, 0, PIPE_CONTROL, flags, scratch, 0]
}

/// The register is read back because the load is only done then.
pub fn use_tables(base: u32, scratch: u32) -> [u32; 12] {
    const ALL_2_GIB: u32 = u32::MAX;
    [
        LOAD_REGISTER,
        TABLES_VALID,
        ALL_2_GIB,
        LOAD_REGISTER,
        TABLES,
        base,
        STORE_REGISTER | IN_GLOBAL_TABLE,
        TABLES,
        scratch,
        LOAD_REGISTER,
        INSTRUCTION_MODE,
        set(INVALIDATES_TABLES),
    ]
}

pub fn use_context(image: u32, is_new: bool) -> [u32; 6] {
    const ALLOWED: u32 = 1;
    let restores = if is_new { RESTORES_NOTHING } else { 0 };
    let flags = CONTEXT_IN_GLOBAL_TABLE | SAVES_STREAMER | RESTORES_STREAMER | restores;
    [SWITCHES, NOTHING, SET_CONTEXT, image | flags, NOTHING, SWITCHES | ALLOWED]
}

/// Transform feedback goes on where it was, unless a program wants it to start again.
pub fn reset_streams() -> [u32; 12] {
    let reset = |stream: u32| [LOAD_REGISTER, STREAM_OFFSETS + stream * 4, 0];
    let mut commands = [NOTHING; 12];
    commands.copy_from_slice([0, 1, 2, 3].map(reset).as_flattened());
    commands
}

pub fn run(batch: u32) -> [u32; 2] {
    [START_BATCH | BATCH_IN_OWN_TABLES | BATCH_WITHOUT_RIGHTS, batch]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_keep_the_ring_in_steps_of_eight_bytes() {
        assert!(finish(0, 0).len().is_multiple_of(2) && forget(0).len().is_multiple_of(2));
        assert!(use_tables(0, 0).len().is_multiple_of(2) && use_context(0, true).len().is_multiple_of(2));
    }

    #[test]
    fn commands_have_the_codes_of_the_manual() {
        assert_eq!((END_OF_BATCH, INTERRUPT, SET_CONTEXT), (0x0500_0000, 0x0100_0000, 0x0C00_0000));
        assert_eq!((LOAD_REGISTER, STORE_REGISTER | IN_GLOBAL_TABLE), (0x1100_0001, 0x1240_0001));
        assert_eq!(run(0x1000), [0x1880_2100, 0x1000]);
        assert_eq!(finish(0x40, 7)[..4], [0x7A00_0002, 0x0110_50A1, 0x40, 7]);
        assert_eq!(use_context(0x1_0000, true)[3], 0x1_010D);
    }
}
