use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ulib::memory::Mapping;
use ulib::system::*;
use ulib::{files, sleep_ms};

use super::descriptor_test::{new_pipe, number};
use super::process_test::{start_check, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("/proc/self/stat: the fields", stat_has_fields),
    ("/proc/self/stat: page faults", faults_are_counted),
    ("/proc/self/statm: sizes", memory_sizes),
    ("/proc/self/smaps: mapped memory", mappings_are_listed),
    ("/proc/self/io: written bytes", written_bytes_are_counted),
    ("/proc/self/comm: a new name", process_changes_name),
    ("/proc/self/auxv: page size and entry", start_values_are_there),
    ("/proc/self/fd: open files", open_files_are_listed),
    ("/proc/PID/wchan: what it waits for", waiting_place_is_named),
    ("/proc/stat: the processors", machine_counts),
    ("/proc/diskstats: a disk that was read", disks_are_counted),
    ("/proc/kmsg: a line from a program", line_reaches_log),
    ("/proc/acpi: the devices", devices_are_listed),
    ("/proc/sysrq-trigger: memory and the killer", system_requests_work),
];

fn text(name: &str) -> Result<String, String> {
    const MOST_BYTES: usize = 64 << 10;
    let bytes = files::read_start(name, MOST_BYTES).filter(|bytes| !bytes.is_empty());
    bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).ok_or_else(|| format!("no {name}"))
}

pub fn number_after(name: &str, key: &str) -> Option<i64> {
    let text = text(name).ok()?;
    let rest = text.lines().find_map(|line| line.strip_prefix(key))?;
    rest.trim_start_matches([':', ' ', '\t']).split_ascii_whitespace().next()?.parse().ok()
}

fn stat_has_fields() -> Outcome {
    let line = text("/proc/self/stat")?;
    let (start, rest) = expect(line.split_once('('), "name")?;
    let state = expect(rest.rsplit_once(") "), "state")?.1;
    check(start.trim().parse().ok() == thread_id(), "the number of another process")?;
    check(state.starts_with(['R', 'S', 'Z', 'T']), "an unknown state")?;
    check(line.matches(' ').count() >= 23, "fields are missing")
}

fn faults_are_counted() -> Outcome {
    const PAGES: usize = 100;
    const FAULTS_AFTER_NAME: usize = 7;
    let count = || {
        let line = text("/proc/self/stat").ok()?;
        line.rsplit_once(") ")?.1.split_ascii_whitespace().nth(FAULTS_AFTER_NAME)?.parse::<usize>().ok()
    };
    let mut memory = expect(Mapping::new(PAGES * 4096), "memory")?;
    let before = expect(count(), "number")?;
    memory.bytes_mut().iter_mut().step_by(4096).for_each(|byte| *byte = 1);
    check(count().is_some_and(|now| now >= before + PAGES), "it did not rise by one for each page")
}

fn memory_sizes() -> Outcome {
    let line = text("/proc/self/statm")?;
    let sizes: Vec<u64> = line.split_ascii_whitespace().filter_map(|size| size.parse().ok()).collect();
    check(sizes.len() >= 7, "sizes are missing")?;
    check(0 < sizes[1] && sizes[1] <= sizes[0], "more is present than mapped")
}

fn mappings_are_listed() -> Outcome {
    const LEN: usize = 64 * 4096;
    let mut memory = expect(Mapping::new(LEN), "memory")?;
    memory.bytes_mut().iter_mut().step_by(4096).for_each(|byte| *byte = 1);
    let list = text("/proc/self/smaps")?;
    check(list.contains(&format!("{:x}", memory.start())), "it is not in the list")
}

fn written_bytes_are_counted() -> Outcome {
    let count = || number_after("/proc/self/io", "wchar");
    let before = expect(count(), "number")?;
    let [_output, input] = new_pipe()?;
    write(input, &[b'x'; 64]);
    check(count().is_some_and(|now| now >= before + 64), "it did not rise")
}

fn process_changes_name() -> Outcome {
    set_own_name(PR_SET_NAME, Name(b"vacuum"));
    let mut name = [0; 20];
    own_name(PR_GET_NAME, &mut name);
    check(name.starts_with(b"vacuum\0"), "the name does not change")?;
    check(text("/proc/self/comm")?.trim() == "vacuum", "/proc has another name")
}

fn start_values_are_there() -> Outcome {
    const PAGE_SIZE: u64 = 6;
    const ENTRY: u64 = 9;
    let bytes = expect(files::read_start("/proc/self/auxv", 256), "list")?;
    let words: Vec<_> = bytes.as_chunks().0.iter().map(|word| u64::from_le_bytes(*word)).collect();
    let pairs: Vec<_> = words.as_chunks().0.iter().map(|&[kind, value]| (kind, value)).collect();
    check(pairs.contains(&(PAGE_SIZE, 4096)), "another page size")?;
    check(pairs.iter().any(|&(kind, value)| kind == ENTRY && value != 0), "no entry")?;
    check(pairs.contains(&(0, 0)), "the list has no end")
}

fn open_files_are_listed() -> Outcome {
    files::write("/tmp/pf.txt", b"x");
    new_pipe()?;
    expect(open(Name(b"/tmp/pf.txt"), O_RDONLY), "file")?;
    let list = text("/proc/self/fd")?;
    check(list.contains("pipe") && list.contains("file"), "one is missing")
}

fn waiting_place_is_named() -> Outcome {
    let [output, input] = new_pipe()?;
    let [own_output, own_input] = new_pipe()?;
    let child = start_check(|| {
        write(own_input, &thread_id().unwrap_or(0).to_le_bytes());
        read(output, &mut [0]) == Some(1)
    })?;
    let thread = expect(number(own_output), "number")?;
    sleep_ms(250);
    let place = text(&format!("/proc/{thread}/wchan"))?;
    write(input, b"x");
    check(went_well(child), "the child failed")?;
    check(place.trim() != "0", "it does not wait")
}

fn machine_counts() -> Outcome {
    const YEAR_2017: i64 = 1_500_000_000;
    let value = |key| number_after("/proc/stat", key).unwrap_or(-1);
    let first_line = text("/proc/stat")?;
    let fields = first_line.lines().next().unwrap_or("").split_ascii_whitespace();
    check(first_line.starts_with("cpu") && fields.count() > 10, "the processors have too few numbers")?;
    let before = value("ctxt");
    sleep_ms(60);
    check(before > 0 && value("ctxt") > before, "nothing else ran")?;
    check(value("btime") > YEAR_2017 && value("procs_running") >= 1, "no start time or no process")
}

fn disks_are_counted() -> Outcome {
    const READS: usize = 3;
    let list = text("/proc/diskstats")?;
    let reads = list.lines().filter_map(|line| line.split_ascii_whitespace().nth(READS)?.parse::<u64>().ok());
    check(reads.sum::<u64>() > 0, "no disk was read")
}

fn line_reaches_log() -> Outcome {
    const LINE: &str = "a feature test's line";
    check(files::write("/dev/kmsg", LINE.as_bytes()), "it was refused")?;
    check(text("/proc/kmsg")?.contains(LINE), "it is not there")
}

fn devices_are_listed() -> Outcome {
    let [all, devices, _methods, pci, system, value, found] =
        [0, 1, 2, 3, 4, 5, 6].map(|what| about_acpi(what).unwrap_or(0));
    check(all > 0 && devices > 0 && (pci == 1 || system == 1), "names are missing")?;
    check(value == found, "a computed value differs from the one in the table")?;
    let list = text("/proc/acpi")?;
    check(["DSDT", "Devi", "PCI0"].iter().all(|word| list.contains(word)), "the list lacks a word")
}

fn system_requests_work() -> Outcome {
    const REQUESTS: &str = "/proc/sysrq-trigger";
    check(files::write(REQUESTS, b"m") && text("/proc/kmsg")?.contains("sysrq"), "it does not print the memory")?;
    let victim = super::limits_test::start_victim()?;
    check(files::write(REQUESTS, b"f"), "the killer was refused")?;
    check(!went_well(victim), "the process lives on")
}
