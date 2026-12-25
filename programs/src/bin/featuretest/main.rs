#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use descriptor_test::is_ready;
use process_test::start_to_end_it;
use ulib::process::{end, wait_for};
use ulib::{files, print, program, sleep_ms, system};

mod descriptor_test;
mod files_test;
mod ipc_test;
mod limits_test;
mod machine_test;
mod memory_test;
mod network_test;
mod path_test;
mod proc_test;
mod process_test;
mod rights_test;
mod scheduling_test;
mod signal_test;
mod socket_test;
mod terminal_test;
mod thread_test;
mod time_test;

type Outcome = Result<(), String>;
type Test = (&'static str, fn() -> Outcome);

const GROUPS: [&[Test]; 17] = [
    process_test::TESTS,
    thread_test::TESTS,
    memory_test::TESTS,
    ipc_test::TESTS,
    files_test::TESTS,
    rights_test::TESTS,
    signal_test::TESTS,
    network_test::TESTS,
    descriptor_test::TESTS,
    socket_test::TESTS,
    scheduling_test::TESTS,
    terminal_test::TESTS,
    path_test::TESTS,
    proc_test::TESTS,
    time_test::TESTS,
    limits_test::TESTS,
    machine_test::TESTS,
];

const LEAVE: &[u8] = b"leave with 7";
const SAVE_ADDRESS: &[u8] = b"save address";
const SAVE_ARGUMENT: &[u8] = b"save argument ";
const ARGUMENT_FILE: &str = "/tmp/argument";
const ADDRESS_FILE: &str = "/tmp/address";

fn check(is_true: bool, what: &str) -> Outcome {
    if is_true { Ok(()) } else { Err(what.into()) }
}

fn expect<T>(value: Option<T>, what: &str) -> Result<T, String> {
    value.ok_or_else(|| format!("no {what}"))
}

fn report(line: &str) {
    print!("{line}");
    files::write("/dev/kmsg", line.as_bytes());
}

/// Each test has a process of its own, so that one that crashes, hangs or gives up its rights does not end the others.
fn run_test((name, test): &Test) -> bool {
    const MOST_MS: i64 = 15_000;
    let child = start_to_end_it(|| {
        system::set_group(0, 0);
        let outcome = test();
        if let Err(message) = &outcome {
            report(&format!("[FAIL] feature {name}: {message}\n"));
        }
        outcome.is_err().into()
    });
    let code = child.ok().and_then(|child| {
        if let Some(process) = system::open_process(child.process) {
            if !is_ready(process as i32, system::POLLIN, MOST_MS) {
                report(&format!("[FAIL] feature {name}: it did not end\n"));
                end(child.task);
            }
            system::close(process as i32);
        }
        wait_for(child.process)
    });
    match code {
        Some(0) => print!("  ok  {name}\n"),
        Some(1) => {}
        code => report(&format!("[FAIL] feature {name}: ended with {code:?}\n")),
    }
    code == Some(0)
}

fn run() -> i32 {
    const EXIT_BY_EXEC: i32 = 7;
    const TIME_TO_READ_MS: u32 = 20_000;
    let argument = program::argument();
    let wanted = &argument;
    if wanted == LEAVE {
        return EXIT_BY_EXEC;
    }
    if wanted.starts_with(SAVE_ARGUMENT) {
        return (!files::write(ARGUMENT_FILE, wanted)).into();
    }
    if wanted == SAVE_ADDRESS {
        let address = system::first_mapping(0).unwrap_or(0);
        return (!files::write(ADDRESS_FILE, &address.to_le_bytes())).into();
    }
    let is_boot_test = wanted == b"all";
    let is_wanted = |name: &str| is_boot_test || wanted.is_empty() || name.as_bytes().starts_with(wanted);
    let tests = GROUPS.into_iter().flatten().filter(|(name, _)| is_wanted(name));
    let (mut count, mut failed) = (0, 0);
    for test in tests {
        count += 1;
        failed += i32::from(!run_test(test));
    }
    print!("{failed} of {count} tests failed\n");
    if !is_boot_test {
        sleep_ms(TIME_TO_READ_MS);
    }
    failed
}

ulib::main!(run);
