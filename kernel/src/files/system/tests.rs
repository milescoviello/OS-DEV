use core::ffi::CStr;
use core::fmt::Write;
use std::sync::{Mutex, PoisonError};

use testkit::{Fold, Recording, Rng};

use super::kernel::{self, Text, Times, Totals};
use super::{SYSTEM, hardware, process};
use crate::console;
use crate::cpu::Registers;
use crate::files::{FileSystem, Path};
use crate::memory::space::WorkingSet;
use crate::processes::Title;
use crate::timer;

const TITLES: [&CStr; 3] = [c"shell", c"a program", c"x"];

fn add(fold: &mut Fold, print: impl FnOnce(&mut String) -> core::fmt::Result) {
    let mut text = String::new();
    print(&mut text).unwrap();
    fold.number(text.len() as i64);
    fold.bytes(text.as_bytes());
}

fn tasks(values: &[u64; 64]) -> Vec<kernel::Task> {
    let task = |index: usize| {
        let value = values[20 + index];
        kernel::Task {
            id: index as i32 + 1,
            state: (value % 6) as i32,
            title: (!index.is_multiple_of(4)).then(|| Title::new(TITLES[index % 3].to_bytes())),
            run_ms: value >> 8 & 0xFF_FFFF,
            switches: value >> 20 & 0xF_FFFF,
            wait_ms: value >> 30 & 0xFFFF,
            waits_in: if value & 64 != 0 { value } else { 0 },
            nice: (value >> 12 & 31) as i32 - 16,
            policy: (value >> 40 & 3) as i32,
            priority: (value >> 44 & 63) as i32,
        }
    };
    (0..3 + (values[5] % 5) as usize).map(task).collect()
}

fn print_kernel(fold: &mut Fold, values: &[u64; 64], cpus: usize) {
    let (free, total, uptime_ms, tasks) = (values[0], values[0] + values[1], values[2], tasks(values));
    let [count, running, blocked] = [4, 5, 6].map(|index| values[index] % 100);
    add(fold, |out| kernel::memory(out, total, free, 0));
    add(fold, |out| kernel::uptime(out, uptime_ms));
    add(fold, |out| kernel::load(out, [10, 11, 12].map(|index| values[index] % 20_000), running, count));
    add(fold, |out| kernel::processes(out, &tasks));
    let times: Vec<_> = values[13..]
        .as_chunks::<3>()
        .0
        .iter()
        .take(cpus)
        .map(|&[user_ms, system_ms, idle_ms]| Times { user_ms, system_ms, idle_ms: idle_ms.min(uptime_ms) })
        .collect();
    let (now, switches, tasks_made) = (values[3], values[7], values[8] % 100_000);
    let totals = Totals { uptime_ms, now, switches, tasks_made, running, blocked, cpus };
    add(fold, |out| kernel::statistics(out, &times, &totals));
    add(fold, |out| {
        kernel::interrupts(out, |line| Some(values[40 + line]).filter(|value| value % 3 != 0).unwrap_or(0))
    });
    add(fold, |out| kernel::schedule(out, &tasks, count, uptime_ms, values[9], (total, free)));
}

fn frame(values: &[u64; 64]) -> Registers {
    const WORDS: usize = size_of::<Registers>() / 8;
    let words: [u64; WORDS] = core::array::from_fn(|index| values[index % 64].wrapping_mul(0x9E37_79B9_7F4A_7C15));
    // SAFETY: the registers are numbers, and both have the same size.
    unsafe { core::mem::transmute(words) }
}

fn print_process(fold: &mut Fold, values: &[u64; 64], memory: &[u8]) {
    let usage = || process::Usage { resident: values[34] % 100_000, heap_bytes: values[38] % 100_000_000 };
    let [referenced, dirty, writable] = [35, 36, 37].map(|index| values[index] % 1000);
    let pages = WorkingSet { resident: values[34] % 100_000, referenced, dirty, writable };
    let task = &tasks(values)[1];
    let statistics = process::Statistics {
        id: 2,
        title: Text(TITLES[1].to_bytes()),
        state: usize::try_from(task.state).unwrap() % 5,
        parent: 1,
        group: 2,
        session: 3,
        faults: [values[39], values[40]],
        user_ms: values[31],
        system_ms: values[32],
        nice: (values[33] % 40) as i32 - 20,
        usage: usage(),
    };
    let byte_at = |address: u64| {
        let is_there = (0x4000_0000..0x8000_1000).contains(&address) && !address.is_multiple_of(7);
        is_there.then(|| memory[address as usize % memory.len()])
    };
    add(fold, |out| process::transfers(out, values[41], values[42]));
    add(fold, |out| process::sizes(out, &usage()));
    add(fold, |out| process::working_set(out, 2, &pages));
    add(fold, |out| process::statistics(out, &statistics));
    add(fold, |out| process::registers(out, (values[43] & 1 != 0).then(|| frame(values)).as_ref()));
    add(fold, |out| process::steps(out, &values[45..45 + (values[44] % 5) as usize]));
    for wanted in [&b"40000010/40"[..], b"40000ffc", b"4000000a/999"] {
        add(fold, |out| process::memory(out, wanted, byte_at));
    }
    for text in [process::MOUNTS, process::MOUNTS_WITH_NUMBERS, process::MOUNTS] {
        add(fold, |out| out.write_str(text));
    }
}

fn print_card(fold: &mut Fold, values: &[u64; 64]) {
    let card = match values[62] % 3 {
        0 => Some(hardware::VIRTIO),
        1 => Some(hardware::Card {
            is_virtio: false,
            ids: values[0] as u32,
            subsystem: values[0x2C / 4] as u32,
            class: values[2] as u32,
            place: ((values[61] % 256) as u32, (values[60] % 32) as u32, (values[59] % 8) as u32),
            driver: Some("nouveau"),
        }),
        _ => None,
    };
    for file in hardware::FILES {
        match card {
            Some(card) => add(fold, |out| hardware::card_file(out, card, file)),
            None => fold.number(-1),
        }
    }
}

#[test]
fn the_text_is_the_same_as_from_the_c() {
    let mut recording = Recording::open("proc");
    let mut rng = Rng::new(40);
    let memory: Vec<u8> = (0..4096).map(|_| rng.byte()).collect();
    for round in 0..60 {
        let values: [u64; 64] = core::array::from_fn(|_| {
            let value = rng.next_u64();
            value >> (16 + rng.below(40))
        });
        let mut fold = Fold::default();
        print_kernel(&mut fold, &values, 1 + round % 4);
        recording.check_fold(&format!("kernel {round}"), &mut fold);
        print_process(&mut fold, &values, &memory);
        recording.check_fold(&format!("process {round}"), &mut fold);
        print_card(&mut fold, &values);
        recording.check_fold(&format!("card {round}"), &mut fold);
    }
    recording.finish();
}

#[test]
fn a_path_names_a_program_and_its_file() {
    assert_eq!(process::split(b"12/stat"), Some((12, &b"stat"[..])));
    assert_eq!(process::split(b"12/mem/40000000/16"), Some((12, &b"mem/40000000/16"[..])));
    for wrong in [&b"12"[..], b"12/", b"012/stat", b"x/stat", b"/stat", b"99999999999/stat", b""] {
        assert_eq!(process::split(wrong), None);
    }
}

static WRITES_THE_LOG: Mutex<()> = Mutex::new(());

#[test]
fn a_program_that_reads_the_log_once_gets_its_newest_part() {
    let _alone = WRITES_THE_LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let log = Path::new(&[b"/proc/kmsg"]).unwrap();
    let device = Path::new(&[b"/dev/kmsg"]).unwrap();
    (0..100).for_each(|_| console::add_to_log(b"an old line"));
    console::add_to_log(b"the newest line");
    let mut out = [1; 17];
    for path in [&log, &device] {
        assert_eq!(SYSTEM.read_once(path, &mut out), Ok(16));
        assert_eq!(out, *b"the newest line\n\0");
    }
    assert_eq!(SYSTEM.read(&log, 0, &mut out), Ok(17));
    assert_ne!(out[..15], *b"the newest line");
}

#[test]
fn each_read_of_the_log_device_gives_one_record_until_the_end() {
    let _alone = WRITES_THE_LOG.lock().unwrap_or_else(PoisonError::into_inner);
    let device = Path::new(&[b"/dev/kmsg"]).unwrap();
    console::add_to_log(b"one");
    console::add_to_log(b"\n");
    timer::pass(timer::HZ);
    console::add_to_log(b"and another");
    let (mut offset, mut records) = (0, Vec::new());
    let mut out = [0; 256];
    while let Ok(len @ 1..) = SYSTEM.read(&device, offset, &mut out) {
        records.push(out[..len].to_vec());
        offset += len as u64;
    }
    let texts: Vec<_> = records.iter().map(|record| record.splitn(2, |&byte| byte == b';').nth(1).unwrap()).collect();
    assert_eq!(texts[texts.len() - 2..], [&b"one\n"[..], b"and another\n"]);
    let time_us =
        |record: &[u8]| -> u64 { str::from_utf8(record).unwrap().split(',').nth(2).unwrap().parse().unwrap() };
    let [first, second] = [2, 1].map(|back| time_us(&records[records.len() - back]));
    assert!(second >= first + 1_000_000, "{first} and {second}");
    assert!(
        records.iter().all(|record| record.starts_with(b"6,") && record.iter().filter(|&&b| b == b'\n').count() == 1)
    );
}
