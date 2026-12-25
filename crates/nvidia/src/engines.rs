use crate::registers::{Registers, is_error, say};

const LIST: u32 = 0x02_2700;
const ENTRIES: u32 = 64;
const READER_COUNT: u32 = 0x00_2004;
const READER_LISTS: u32 = 0x00_2390;
const MOST_READERS: u32 = 16;
const GRAPHICS: u32 = 0;
const COPIES: [u32; 4] = [0x01, 0x02, 0x03, 0x13];
const IS_CONTINUED: u32 = 1 << 31;
const HAS_RUN_LIST: u32 = 1 << 4;
const HAS_RESET: u32 = 1 << 2;

#[derive(Clone, Copy, Default)]
struct Engine {
    kind: Option<u32>,
    run_list: Option<u32>,
    reset: Option<u32>,
}

pub struct CopyEngine {
    pub run_list: u32,
    pub reset: Option<u32>,
    pub reader: Option<u32>,
    pub readers: u32,
}

/// Several entries describe one engine, and the last one of them says that nothing follows.
pub fn find_copy_engine(registers: &mut Registers) -> Option<CopyEngine> {
    let mut graphics = None;
    let mut copies = [Engine::default(); 8];
    let mut found = 0;
    let mut engine = Engine::default();
    for number in 0..ENTRIES {
        let entry = registers.read(LIST + number * 4);
        if is_error(entry) {
            say!(registers, "the list of engines cannot be read: {entry:#010x}");
            return None;
        }
        match entry & 3 {
            0 => continue,
            1 => {}
            2 => {
                engine.run_list = (entry & HAS_RUN_LIST != 0).then_some(entry >> 21 & 0xF).or(engine.run_list);
                engine.reset = (entry & HAS_RESET != 0).then_some(entry >> 9 & 0x1F).or(engine.reset);
            }
            _ => engine.kind = Some(entry >> 2 & 0x1FFF_FFFF),
        }
        if entry & IS_CONTINUED != 0 {
            continue;
        }
        match engine.kind {
            Some(GRAPHICS) => graphics = engine.run_list,
            Some(kind) if COPIES.contains(&kind) && found < copies.len() => {
                copies[found] = engine;
                found += 1;
            }
            _ => {}
        }
        engine = Engine::default();
    }
    let readers = registers.read(READER_COUNT) & 0xFF;
    let engine = copies[..found].iter().find(|engine| engine.run_list.is_some() && engine.run_list != graphics)?;
    let run_list = engine.run_list?;
    let mut numbers = 0..readers.min(MOST_READERS);
    let reader = numbers.find(|number| registers.read(READER_LISTS + number * 4) & 1 << run_list != 0);
    say!(registers, "copy engine on run list {run_list}, read by unit {reader:?} of {readers}");
    Some(CopyEngine { run_list, reset: engine.reset, reader, readers })
}
