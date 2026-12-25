use std::boxed::Box;
use std::collections::HashMap;
use std::fmt::Arguments;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::vec::Vec;

use testkit::{Fold, Recording, Rng};

use crate::firmware::Firmware;
use crate::nouveau::{Refusal, parameter, use_object};
use crate::registers::Registers;
use crate::rom::Rom;
use crate::{Card, Description, Driver, Files, Setup, security};

const IDS: u32 = 0x1D01_10DE;
const SESSIONS: usize = 50;
const WINDOW: u32 = 0x100_0000;
const PORTS: [u32; 2] = [0x08_7AC4, 0x08_71C4];
const ROM: u32 = 0x30_0000;
const ROM_COPY: u32 = 0x3000_0000;
const NAMES: [&str; 20] = [
    "acr/bl.bin",
    "acr/ucode_load.bin",
    "acr/unload_bl.bin",
    "acr/ucode_unload.bin",
    "gr/fecs_bl.bin",
    "gr/fecs_inst.bin",
    "gr/fecs_data.bin",
    "gr/fecs_sig.bin",
    "gr/gpccs_bl.bin",
    "gr/gpccs_inst.bin",
    "gr/gpccs_data.bin",
    "gr/gpccs_sig.bin",
    "gr/sw_ctx.bin",
    "gr/sw_nonctx.bin",
    "gr/sw_bundle_init.bin",
    "gr/sw_method_init.bin",
    "sec2/desc.bin",
    "sec2/image.bin",
    "sec2/sig.bin",
    "nvdec/scrubber.bin",
];

#[derive(Default)]
struct Replay {
    rom: Arc<Vec<u8>>,
    answers: HashMap<(u32, u32), Vec<u32>>,
    latest: HashMap<u32, u32>,
    memory: HashMap<u32, u32>,
    checkpoints: Vec<u8>,
    fold: Fold,
    writes: u32,
    waited: u32,
    has_rom_shadow: bool,
}

impl Replay {
    fn note_write(&mut self, place: u32, value: u32) {
        self.fold.words(&[self.waited, place, value]);
        self.writes += 1;
        self.latest.insert(place, value);
        if self.writes.is_multiple_of(4096) {
            let index = self.writes as usize / 4096 - 1;
            let recorded = self.checkpoints[index * 2..][..2].to_vec();
            assert_eq!(
                recorded,
                (self.fold.value() as u16).to_le_bytes(),
                "a write before number {} differs",
                self.writes
            );
        }
    }

    fn recorded(&mut self, place: u32) -> Option<u32> {
        let answers = self.answers.get_mut(&(self.writes, place))?;
        let value = if PORTS.contains(&place) { answers.remove(0) } else { answers[0] };
        self.latest.insert(place, value);
        Some(value)
    }

    fn answer(&mut self, place: u32) -> u32 {
        let recorded = self.recorded(place).or_else(|| self.latest.get(&place).copied());
        recorded.unwrap_or_else(|| panic!("after {} writes, the C has not read {place:#x}", self.writes))
    }

    fn rom_word(&self, at: u32) -> u32 {
        u32::from_le_bytes(self.rom[at as usize..][..4].try_into().unwrap())
    }

    fn video_memory(&self, register: u32) -> u32 {
        (self.latest[&0x1700] << 16) + (register & 0xF_FFFF)
    }
}

#[derive(Clone, Default)]
struct Recorded(Arc<Mutex<Replay>>);

impl Card for Recorded {
    fn read(&mut self, register: u32) -> u32 {
        let mut replay = self.0.lock().unwrap();
        match register {
            ROM..0x34_0000 => {
                assert!(!replay.has_rom_shadow);
                replay.rom_word(register - ROM)
            }
            0x70_0000..0x80_0000 => {
                let address = replay.video_memory(register);
                let known = replay.recorded(register).or_else(|| replay.memory.get(&address).copied());
                known.unwrap_or_else(|| match address.checked_sub(ROM_COPY) {
                    Some(offset) if offset < 0x4_0000 => replay.rom_word(offset),
                    _ => 0,
                })
            }
            _ => replay.answer(register),
        }
    }

    fn write(&mut self, register: u32, value: u32) {
        let mut replay = self.0.lock().unwrap();
        replay.note_write(register, value);
        if (0x70_0000..0x80_0000).contains(&register) {
            let address = replay.video_memory(register);
            replay.memory.insert(address, value);
        }
    }

    fn read_byte(&mut self, register: u32) -> u8 {
        self.0.lock().unwrap().answer(register) as u8
    }

    fn write_byte(&mut self, register: u32, value: u8) {
        self.0.lock().unwrap().note_write(register, value.into());
    }

    fn read_memory(&mut self, offset: u32) -> u32 {
        self.0.lock().unwrap().answer(WINDOW + offset)
    }

    fn write_memory(&mut self, offset: u32, value: u32) {
        self.0.lock().unwrap().note_write(WINDOW + offset, value);
    }

    fn replace_rom_shadow(&mut self, is_on: bool) -> bool {
        core::mem::replace(&mut self.0.lock().unwrap().has_rom_shadow, is_on)
    }

    fn wait(&mut self, time: Duration) {
        self.0.lock().unwrap().waited += time.as_millis() as u32;
    }

    fn microseconds(&mut self) -> u64 {
        0
    }

    fn log(&mut self, message: Arguments) {
        std::println!("{message}");
    }
}

struct Numbers<'a>(&'a [u8]);

impl Numbers<'_> {
    fn next(&mut self) -> Option<u32> {
        let len = self.0.iter().position(|byte| byte & 0x80 == 0)? + 1;
        let (number, rest) = self.0.split_at(len);
        self.0 = rest;
        Some(number.iter().rev().fold(0, |value, byte| value << 7 | u32::from(byte & 0x7F)))
    }
}

fn unpack_rom(packed: &[u8]) -> Vec<u8> {
    let mut rom = Vec::new();
    let mut numbers = Numbers(packed);
    while let (Some(zeros), Some(len)) = (numbers.next(), numbers.next()) {
        rom.resize(rom.len() + zeros as usize, 0);
        let (bytes, rest) = numbers.0.split_at(len as usize);
        rom.extend_from_slice(bytes);
        numbers.0 = rest;
    }
    rom.resize(0x4_0000, 0);
    rom
}

fn unpack_answers(packed: &[u8]) -> HashMap<(u32, u32), Vec<u32>> {
    let mut answers: HashMap<_, Vec<u32>> = HashMap::new();
    let mut numbers = Numbers(packed);
    let mut writes = 0;
    while let (Some(more), Some(place), Some(value)) = (numbers.next(), numbers.next(), numbers.next()) {
        writes += more;
        answers.entry((writes, place)).or_default().push(value);
    }
    answers
}

#[derive(Clone)]
struct Stored(Vec<Option<Vec<u8>>>);

impl Files for Stored {
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0[NAMES.iter().position(|known| *known == name)?].clone()
    }
}

fn read_files(recording: &mut Recording) -> Stored {
    Stored(NAMES.iter().map(|_| Some(recording.read("file"))).collect())
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn check_requests(recording: &mut Recording, card: &Description, random: &mut Rng) {
    const SIZES: [usize; 13] = [0, 23, 24, 31, 32, 55, 56, 72, 135, 136, 200, 512, 513];
    const NUMBERS: [u32; 8] = [0x40, 0x42, 0x47, 0x47, 0x47, 0x47, 0x47, 0x51];
    let mut fold = Fold::default();
    for turn in 0..2000u64 {
        let (size, number) = (SIZES[random.below(13)], NUMBERS[random.below(8)]);
        let [kind, method, is_plain] = [6, 3, 2].map(|limit| random.below(limit) as u8);
        let mut data: Vec<u8> = (0..600).map(|_| random.byte()).collect();
        let result = match number {
            0x40 => {
                data[..8].copy_from_slice(&(turn % 20).to_le_bytes());
                let value = parameter(card, IDS, turn % 20);
                value.map_or(-22, |value| {
                    data[8..16].copy_from_slice(&value.to_le_bytes());
                    0
                })
            }
            0x42 => -19,
            0x47 => {
                (data[1], data[25]) = (kind, method * is_plain);
                if is_plain != 0 {
                    data[52..56].copy_from_slice(&[0x80, 0, 0, 0]);
                }
                match (24..=512).contains(&size).then(|| use_object(card, &mut data[..size])) {
                    None => -14,
                    Some(Ok(())) => 0,
                    Some(Err(Refusal::Invalid)) => -22,
                    Some(Err(Refusal::Unknown)) => -38,
                }
            }
            _ => -38,
        };
        fold.number(result);
        fold.bytes(&data);
        if turn % 100 == 99 {
            recording.check_fold("requests", &mut fold);
        }
    }
}

#[test]
fn drives_the_card_like_the_c() {
    let mut recording = Recording::open("nvidia");
    let mut files = read_files(&mut recording);
    let mut rom = Arc::default();
    for session in 0..SESSIONS {
        std::println!("session {session}");
        let may_write = recording.read("may_write") != [0];
        if session == 0 || session >= 32 {
            rom = Arc::new(unpack_rom(&recording.read("rom")));
        }
        let answers = unpack_answers(&recording.read("answers"));
        let checkpoints = recording.read("checkpoints");
        let card = Recorded::default();
        *card.0.lock().unwrap() =
            Replay { rom: Arc::clone(&rom), answers, checkpoints, has_rom_shadow: true, ..Replay::default() };
        let driver = Driver::start(Box::new(card.clone()), &Setup { may_write, ids: IDS, memory_window: 1 << 28 });
        let state = |card: &Recorded| {
            let replay = card.0.lock().unwrap();
            assert!(replay.has_rom_shadow);
            [replay.writes, replay.fold.value() as u32]
        };
        let description = driver.as_ref().map(Driver::description);
        let has_started = description.is_some_and(|card| card.has_started);
        let memory = description.map_or(0, |card| card.memory_mib);
        let [writes, fold] = state(&card);
        let starts_graphics = u32::from(has_started);
        recording.check(
            "start",
            &words(&[driver.is_some().into(), has_started.into(), memory, starts_graphics, writes, fold]),
        );
        if let Some(mut driver) = driver.filter(|_| has_started) {
            driver.start_graphics(&mut files);
        }
        recording.check("firmware", &words(&state(&card)));
        if session == 0 {
            check_requests(&mut recording, &description.unwrap(), &mut Rng::new(0));
        }
    }
    recording.finish();
}

struct Noise(Rng, bool);

impl Card for Noise {
    fn read(&mut self, register: u32) -> u32 {
        let Self(random, is_loud) = self;
        if *is_loud { random.next_u64() as u32 } else { u32::from(register == 0) * 0x1380_00A1 }
    }

    fn write(&mut self, register: u32, _: u32) {
        assert!(register < WINDOW && register.is_multiple_of(4));
    }

    fn read_byte(&mut self, _: u32) -> u8 {
        self.0.byte()
    }

    fn write_byte(&mut self, _: u32, _: u8) {}

    fn read_memory(&mut self, _: u32) -> u32 {
        self.0.next_u64() as u32
    }

    fn write_memory(&mut self, _: u32, _: u32) {}

    fn replace_rom_shadow(&mut self, is_on: bool) -> bool {
        is_on
    }

    fn wait(&mut self, _: Duration) {}

    fn microseconds(&mut self) -> u64 {
        0
    }

    fn log(&mut self, _: Arguments) {}
}

fn damage(bytes: &mut Vec<u8>, random: &mut Rng) {
    if random.below(4) == 0 {
        bytes.truncate(random.below(bytes.len() as u32 + 1));
    }
    for _ in 0..random.below(6) {
        if !bytes.is_empty() {
            let index = random.below((bytes.len() as u32).min(0x200));
            bytes[index] = random.pick(&[0, 1, 0x40, 0x7F, 0x80, 0xFE, 0xFF]);
        }
    }
}

#[test]
fn survives_damaged_firmware_files() {
    let files = read_files(&mut Recording::open("nvidia"));
    let mut random = Rng::new(1);
    for turn in 0..3000 {
        let mut files = files.clone();
        damage(files.0[random.below(20)].as_mut().unwrap(), &mut random);
        let mut registers = Registers::new(Box::new(Noise(Rng::new(turn), turn % 2 == 0)), true);
        if let Some(firmware) = Firmware::load(&mut files) {
            security::load(&mut registers, firmware, 1 << 28);
        }
    }
    for missing in [0, 1, 4, 5, 6, 7, 8, 9, 10, 11, 16, 17, 18] {
        let mut files = files.clone();
        files.0[missing] = None;
        assert!(Firmware::load(&mut files).is_none(), "{}", NAMES[missing]);
    }
    let mut registers = Registers::new(Box::new(Noise(Rng::new(2), true)), true);
    for _ in 0..200 {
        security::start(&mut registers);
    }
}

impl Driver {
    fn with_rom(card: Box<dyn Card + Send>, rom: &Rom) -> Self {
        let description = Description { identity: 0x1060_00A1, memory_mib: 2048, has_started: false };
        let mut driver = Self { registers: Registers::new(card, true), memory_window: 1 << 28, description };
        driver.run_rom(rom);
        driver
    }
}

#[test]
fn survives_a_damaged_rom() {
    let mut recording = Recording::open("nvidia");
    read_files(&mut recording);
    recording.read("may_write");
    let rom = unpack_rom(&recording.read("rom"));
    let mut random = Rng::new(3);
    for turn in 0..3000 {
        let mut rom = rom.clone();
        for start in [0, 0x200, 0x300, 0x400, 0x700, 0x800, 0x900, 0x3000, 0x3200, 0x3300] {
            for _ in 0..random.below(3) {
                rom[start + random.below(0x60)] = random.byte();
            }
        }
        let card = Noise(Rng::new(turn), turn % 2 == 0);
        let mut driver = Driver::with_rom(Box::new(card), &Rom::new(rom));
        driver.start_graphics(&mut Stored(Vec::from([const { None }; 20])));
    }
}
