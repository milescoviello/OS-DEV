use alloc::string::String;
use alloc::vec::Vec;
use core::arch::asm;

use ulib::memory::Mapping;
use ulib::process::wait_for;
use ulib::signal::{seen, watch};
use ulib::system::*;
use ulib::{files, sleep_ms, uptime_ms};

use super::descriptor_test::new_pipe;
use super::proc_test::number_after;
use super::process_test::{in_child, start, start_check, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("limit: processes", processes_are_limited),
    ("limit: memory", memory_is_limited),
    ("limit: open files", open_files_are_limited),
    ("limit: processor time", processor_time_is_limited),
    ("limit: the length of a file", file_length_is_limited),
    ("limit: a crash report", crash_report_is_limited),
    ("limit: another process sees it", limit_shows),
    ("out of memory: the most suitable process ends", suitable_process_ends),
    ("out of memory: the score", score_follows_adjustment),
];

const NO_LIMIT: u64 = u64::MAX;

fn restrict(resource: u32, most: u64) -> bool {
    set_limit(resource, &rlimit { rlim_cur: most, rlim_max: most }).is_some()
}

fn processes_are_limited() -> Outcome {
    let mut before = rlimit::empty();
    check(limit(RLIMIT_NPROC, &mut before).is_some() && restrict(RLIMIT_NPROC, 1), "it cannot be changed")?;
    let first = start_check(|| {
        sleep_ms(300);
        true
    })?;
    let has_second = start(|| 0).is_ok();
    check(went_well(first) && !has_second, "there are two")
}

fn memory_is_limited() -> Outcome {
    const LEN: usize = 64 << 10;
    restrict(RLIMIT_AS, 4096);
    let limited = Mapping::new(LEN);
    restrict(RLIMIT_AS, NO_LIMIT);
    check(limited.is_none() && Mapping::new(LEN).is_some(), "mapped memory ignores the limit")?;
    restrict(RLIMIT_DATA, 4096);
    check(Vec::<u8>::new().try_reserve_exact(16 << 20).is_err(), "the heap ignores the limit")
}

fn open_files_are_limited() -> Outcome {
    restrict(RLIMIT_NOFILE, 4);
    let count = (0..8).take_while(|_| new_pipe().is_ok()).count();
    check(count == 2, "there is room for another number of pipes")
}

fn processor_time_is_limited() -> Outcome {
    watch(SIGXCPU);
    restrict(RLIMIT_CPU, 1);
    let start = uptime_ms();
    while seen(SIGXCPU) == 0 && uptime_ms() - start < 8000 {}
    check(seen(SIGXCPU) > 0, "no signal after the time")
}

fn file_length_is_limited() -> Outcome {
    let file = expect(open(Name(b"/tmp/fsize.txt"), O_WRONLY | O_CREAT | O_TRUNC), "file")? as i32;
    watch(SIGXFSZ);
    restrict(RLIMIT_FSIZE, 4);
    check(write(file, b"abcd") == Some(4), "it is too short")?;
    check(write(file, b"e").is_none() && seen(SIGXFSZ) == 1, "it is too long, or there was no signal")
}

fn crash_report_is_limited() -> Outcome {
    const REPORT: Name = Name(b"/tmp/core");
    let crash = |most| {
        delete(REPORT);
        in_child(|| {
            restrict(RLIMIT_CORE, most);
            // SAFETY: nothing is mapped at 0, so this ends the process.
            unsafe { asm!("mov dword ptr [{}], 0x1234", in(reg) 0_u64) };
            0
        })?;
        let mut report = statx::empty();
        Ok::<_, String>(about(REPORT, &mut report).map(|_| report.stx_size))
    };
    let len = expect(crash(NO_LIMIT)?, "report without a limit")?;
    check(crash(len)? == Some(len), "it does not fit into its own length")?;
    check(crash(len / 2)?.is_none_or(|less| less <= len / 2), "the report is longer than it may be")?;
    check(crash(1)?.is_none(), "there is a report without room for one")
}

fn limit_shows() -> Outcome {
    limit_of(0, RLIMIT_NPROC, 7, 1);
    check(limit_of(0, RLIMIT_NPROC, 0, 0) == Some(7), "it did not change")?;
    let list = expect(files::read_start("/proc/self/limits", 4096), "list")?;
    check(list.contains(&b'7'), "/proc has another one")
}

const SET_OWN: u32 = 0;
const END_ONE: u32 = 1;
const SCORE_OF: u32 = 2;

pub fn start_victim() -> Result<u32, String> {
    const MOST_SUITABLE: u32 = 1000;
    let victim = start(|| {
        out_of_memory(SET_OWN, MOST_SUITABLE);
        let mut memory = Mapping::new(1 << 20);
        memory.iter_mut().for_each(|memory| memory.bytes_mut().fill(1));
        loop {
            sleep_ms(10);
        }
    })?;
    sleep_ms(250);
    Ok(victim)
}

fn suitable_process_ends() -> Outcome {
    let victim = start_victim()?;
    check(out_of_memory(SCORE_OF, victim).is_some_and(|score| score > 0), "it has no score")?;
    check(out_of_memory(END_ONE, 0) == Some(victim.into()), "another one was chosen")?;
    check(wait_for(victim).is_some(), "it did not end")
}

fn score_follows_adjustment() -> Outcome {
    const ADJUSTMENT: &str = "/proc/self/oom_score_adj";
    let score = || number_after("/proc/self/oom_score", "").unwrap_or(-1);
    let before = score();
    out_of_memory(SET_OWN, 100);
    check(before > 0 && score() - before >= 25_000, "the call does not change it")?;
    out_of_memory(SET_OWN, 0);
    check(number_after(ADJUSTMENT, "") == Some(0), "it does not begin with 0")?;
    check(files::write(ADJUSTMENT, b"500") && number_after(ADJUSTMENT, "") == Some(500), "the file does not change")?;
    check(score() >= 128_000, "the file does not change the score")
}
