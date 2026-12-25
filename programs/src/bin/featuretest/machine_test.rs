use alloc::format;
use alloc::vec::Vec;

use ulib::signal::{seen, watch};
use ulib::system::*;
use ulib::{files, process};

use super::process_test::{in_child, start_check};
use super::{ADDRESS_FILE, Outcome, SAVE_ADDRESS, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("kernel module: from the kernel and from a file", modules_come_and_go),
    ("network card: frames as they are", frames_pass),
    ("address layout: another one for each program", layout_differs),
    ("terminal files: /dev/ptmx", terminal_files_work),
    ("terminal: its size", terminal_has_size),
];

fn modules_come_and_go() -> Outcome {
    const ANSWER: u64 = 42;
    let is_listed = |name: &[u8]| {
        let list = files::read_start("/proc/modules", 4096).unwrap_or_default();
        list.windows(name.len()).any(|part| part == name)
    };
    for (name, is_from_file) in [(&b"testmod"[..], false), (b"TESTMOD", true)] {
        let answer = if is_from_file { load_module(Name(b"/TESTMOD.KO")) } else { load_test_module() };
        check(answer == Some(ANSWER) && is_listed(name), "it was not loaded")?;
        check(remove_module(Name(name)).is_some() && !is_listed(name), "it was not removed")?;
    }
    Ok(())
}

fn frames_pass() -> Outcome {
    const KIND: usize = 12;
    const ADDRESS_REQUEST: [u8; 10] = [0x08, 0x06, 0, 1, 0x08, 0, 6, 4, 0, 1];
    let mut frame = [0; 42];
    frame[..6].fill(0xFF);
    frame[KIND..KIND + ADDRESS_REQUEST.len()].copy_from_slice(&ADDRESS_REQUEST);
    check(send_frame(&frame).is_some(), "it cannot be sent")?;
    let pinger = start_check(|| ping_gateway().is_some())?;
    let is_known = (0..4).any(|_| {
        let mut room = [0; 1600];
        let is_long_enough = receive_frame(&mut room).is_some_and(|len| len >= 14);
        is_long_enough && matches!(room[KIND..KIND + 2], [0x08, 0 | 0x06])
    });
    process::wait_for(pinger);
    check(is_known, "none came")
}

fn layout_differs() -> Outcome {
    const RANGE: core::ops::Range<u64> = 0x1_0000_0000..0x1_0400_0000;
    const PROGRAMS: usize = 3;
    let mut addresses = Vec::new();
    for _ in 0..PROGRAMS {
        in_child(|| {
            process::become_program(b"featuretest", SAVE_ADDRESS);
            1
        })?;
        let address = expect(files::read_start(ADDRESS_FILE, 8), "address")?;
        addresses.push(address.try_into().map_or(0, u64::from_le_bytes));
    }
    check(addresses.iter().all(|address| RANGE.contains(address)), "an address is outside the range")?;
    check(addresses.iter().any(|address| *address != addresses[0]), "all have the same")
}

fn terminal_files_work() -> Outcome {
    use super::descriptor_test::next;
    let keyboard = expect(open(Name(b"/dev/ptmx"), O_RDONLY), "terminal")? as i32;
    let number = expect(terminal_number(keyboard), "number")?;
    let name = format!("/dev/pts/{number}");
    let program = expect(open(Name(name.as_bytes()), O_RDONLY), "other end")? as i32;
    write(keyboard, b"hi\n");
    check(next(program).as_deref() == Some(b"hi\n"), "the line did not arrive")?;
    write(program, b"OK\n");
    let output = next(keyboard).unwrap_or_default();
    check(output.windows(2).any(|part| part == b"OK"), "the output did not arrive")
}

fn terminal_has_size() -> Outcome {
    const SET_FOREGROUND: i32 = 1;
    const SET_SIZE: i32 = 2;
    const GET_SIZE: i32 = 3;
    const SIZE: i32 = 40 << 16 | 120;
    watch(SIGWINCH);
    let end = expect(open_terminal(), "terminal")? as i32;
    control_terminal(end, SET_FOREGROUND, process_id().unwrap_or(0) as i32);
    check(control_terminal(end, SET_SIZE, SIZE).is_some(), "it cannot be set")?;
    check(control_terminal(end, GET_SIZE, 0) == Some(SIZE as u64), "it is another one")?;
    check(seen(SIGWINCH) == 1, "the program got no signal")
}
