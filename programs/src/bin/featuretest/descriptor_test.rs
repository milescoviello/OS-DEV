use alloc::string::String;
use alloc::vec::Vec;

use ulib::ring::{self, Step};
use ulib::signal::{seen, watch};
use ulib::system::*;
use ulib::{files, sleep_ms, thread, uptime_ms};

use super::process_test::{start_check, went_well};
use super::{Outcome, Test, check, expect};

pub const TESTS: &[Test] = &[
    ("pipe: data, then the end", pipe_ends),
    ("pipe: copies of a descriptor", descriptors_are_copied),
    ("pipe: writing to nobody", writing_to_nobody_signals),
    ("poll: what is ready", poll_finds_ready),
    ("poll: a signal ends the wait", signal_ends_poll),
    ("select: what is ready", select_finds_ready),
    ("epoll: errors", list_refuses),
    ("epoll: what is ready, once or as long as it is", list_finds_ready),
    ("epoll: a signal ends the wait", signal_ends_list_wait),
    ("vectors: several buffers in one call", buffers_go_together),
    ("splice and tee: from pipe to pipe", pipes_pass_bytes),
    ("sendfile: from a file to a pipe", file_goes_to_pipe),
    ("fcntl: flags, copies and ranges", descriptors_have_flags),
    ("timer file: once and again and again", timer_file_counts),
    ("process file: it is ready at the end", process_file_is_ready_at_end),
    ("devices: null, random and /proc", devices_can_be_read),
    ("counter file: it adds up, or counts down", counter_adds_up),
    ("counter file: a reader waits", counter_reader_waits),
    ("pipe2: flags from the start", pipe_has_flags_at_once),
    ("standard output and input: through a pipe", standard_files_can_be_pipes),
    ("process file: a file of another process", file_of_other_process),
    ("io_uring: many steps in one call", steps_run_together),
];

const USER_1: u32 = 10;
const BROKEN_PIPE: u32 = 13;

pub fn new_pipe() -> Result<[i32; 2], String> {
    let mut ends = [0; 2];
    expect(pipe(&mut ends), "pipe")?;
    Ok(ends)
}

pub fn next(descriptor: i32) -> Option<Vec<u8>> {
    let mut room = [0; 64];
    let len = read(descriptor, &mut room)?;
    Some(room[..len as usize].into())
}

fn is_next(descriptor: i32, expected: &[u8]) -> bool {
    next(descriptor).as_deref() == Some(expected)
}

pub fn is_ready(descriptor: i32, events: u32, ms: i64) -> bool {
    let mut files = [pollfd { fd: descriptor, events: events as i16, revents: 0xFF }];
    poll(&mut files, 1, ms) == Some(1) && files[0].revents & events as i16 != 0
}

fn pipe_ends() -> Outcome {
    let [output, input] = new_pipe()?;
    let child = start_check(|| close(output).is_some() && write(input, b"hello pipe") == Some(10))?;
    close(input);
    check(is_next(output, b"hello pipe"), "other data came")?;
    check(is_next(output, b""), "the end does not show")?;
    check(went_well(child), "the child could not write")
}

fn descriptors_are_copied() -> Outcome {
    const WANTED: i32 = 9;
    let [output, input] = new_pipe()?;
    check(duplicate_to(input, WANTED) == Some(WANTED as u64), "the copy has another number")?;
    let copy = expect(duplicate(input), "copy")? as i32;
    check(copy > input, "the copy took a number that is in use")?;
    for end in [WANTED, copy] {
        check(write(end, b"copy").is_some() && is_next(output, b"copy"), "a copy does not work")?;
    }
    Ok(())
}

fn writing_to_nobody_signals() -> Outcome {
    let [output, input] = new_pipe()?;
    watch(BROKEN_PIPE);
    close(output);
    check(write(input, b"x").is_none(), "nobody read it, but it was accepted")?;
    check(seen(BROKEN_PIPE) == 1, "no signal")
}

fn poll_finds_ready() -> Outcome {
    let [output, input] = new_pipe()?;
    check(!is_ready(output, POLLIN, 30), "an empty pipe is ready")?;
    check(is_ready(input, POLLOUT, 0), "nothing can be written")?;
    let child = start_check(|| write(input, b"P").is_some())?;
    check(is_ready(output, POLLIN, 1000) && is_next(output, b"P"), "the data does not show")?;
    check(went_well(child), "the child could not write")?;
    let mut files = [pollfd { fd: 999, events: POLLIN as i16, revents: 0 }];
    check(poll(&mut files, 1, 0) == Some(1) && files[0].revents == POLLNVAL as i16, "a file that is not open is fine")
}

fn ends_by_signal(wait: impl FnOnce() -> Option<u64>) -> Outcome {
    const MUCH_LESS_THAN_THE_WAIT_MS: u64 = 2000;
    let child = start_check(|| {
        watch(USER_1);
        let start = uptime_ms();
        wait().is_none() && uptime_ms() - start < MUCH_LESS_THAN_THE_WAIT_MS
    })?;
    sleep_ms(200);
    check(queue_signal(child, USER_1, 0).is_some(), "the signal was not sent")?;
    check(went_well(child), "the wait went on")
}

fn signal_ends_poll() -> Outcome {
    let [output, _input] = new_pipe()?;
    ends_by_signal(|| poll_with_signals(&mut [pollfd { fd: output, events: POLLIN as i16, revents: 0 }], 1, 10_000, 0))
}

fn select_finds_ready() -> Outcome {
    let [output, input] = new_pipe()?;
    let only = |descriptor: i32| {
        let mut set = fd_set::empty();
        set.fds_bits[descriptor as usize / 64] = 1 << (descriptor % 64);
        set
    };
    let holds = |set: &fd_set, descriptor: i32| set.fds_bits == only(descriptor).fds_bits;
    let time = |tv_usec| timeval { tv_sec: 0, tv_usec };
    let mut set = only(output);
    let count = select(output + 1, Some(&mut set), None, 0, &mut time(30_000));
    check(count == Some(0) && !holds(&set, output), "an empty pipe is ready")?;
    let mut set = only(input);
    let count = select(input + 1, None, Some(&mut set), 0, &mut time(0));
    check(count == Some(1) && holds(&set, input), "nothing can be written")?;
    let child = start_check(|| write(input, b"S").is_some())?;
    let mut set = only(output);
    let count = select(output + 1, Some(&mut set), None, 0, &mut time(1_000_000));
    check(count == Some(1) && holds(&set, output) && is_next(output, b"S"), "the data does not show")?;
    check(went_well(child), "the child could not write")?;
    check(select(31, Some(&mut only(30)), None, 0, &mut time(0)).is_none(), "a file that is not open is fine")
}

fn list_refuses() -> Outcome {
    const EXISTS: i64 = 17;
    const NOT_THERE: i64 = 2;
    let [output, input] = new_pipe()?;
    let list = expect(event_list(0), "list")? as i32;
    let event = epoll_event { events: POLLIN, data: 1 };
    let add = || change_list(list, EPOLL_CTL_ADD, output, Some(&event));
    check(add() == Ok(()) && add() == Err(EXISTS), "a file can be added twice")?;
    check(change_list(list, EPOLL_CTL_MOD, input, Some(&event)) == Err(NOT_THERE), "another file can be changed")?;
    check(change_list(list, EPOLL_CTL_DEL, input, None) == Err(NOT_THERE), "another file can be removed")
}

fn list_finds_ready() -> Outcome {
    let [output, input] = new_pipe()?;
    let list = expect(event_list(0), "list")? as i32;
    let add = |events, data| change_list(list, EPOLL_CTL_ADD, output, Some(&epoll_event { events, data })).is_ok();
    let next_event = |ms| {
        let mut events = [epoll_event::empty(); 4];
        let count = wait_for_list(list, &mut events, 4, ms)?;
        (count == 1 && events[0].events & POLLIN != 0).then_some(events[0].data)
    };
    check(add(POLLIN, 0xABCD) && next_event(0).is_none(), "an empty pipe is ready")?;
    write(input, b"x");
    check(next_event(1000) == Some(0xABCD) && next_event(0) == Some(0xABCD), "the data does not show")?;
    check(change_list(list, EPOLL_CTL_DEL, output, None).is_ok(), "it cannot be removed")?;
    check(next_event(0).is_none(), "a removed file is ready")?;
    check(add(POLLIN | EPOLLET, 0xDCBA), "it cannot be added again")?;
    write(input, b"y");
    check(next_event(1000) == Some(0xDCBA), "new data does not show")?;
    check(next_event(0).is_none(), "the same data shows twice")
}

fn signal_ends_list_wait() -> Outcome {
    let [output, _input] = new_pipe()?;
    let list = expect(event_list(0), "list")? as i32;
    let added = change_list(list, EPOLL_CTL_ADD, output, Some(&epoll_event { events: POLLIN, data: 0 }));
    check(added.is_ok(), "the pipe cannot be added")?;
    ends_by_signal(|| wait_for_list_with_signals(list, &mut [epoll_event::empty()], 1, 10_000, 0))
}

fn buffers_go_together() -> Outcome {
    let [output, input] = new_pipe()?;
    check(write_parts(input, [b"Hello, ", b"world!"], None) == Some(13), "not all was written")?;
    let (mut first, mut second) = ([0; 5], [0; 8]);
    check(read_parts(output, [&mut first, &mut second], None) == Some(13), "not all was read")?;
    check(&first == b"Hello" && &second == b", world!", "other data came")
}

fn pipes_pass_bytes() -> Outcome {
    let [output, input] = new_pipe()?;
    let [other_output, other_input] = new_pipe()?;
    write(input, b"hello world");
    check(copy_bytes(output, other_input, 100) == Some(11), "tee did not copy all")?;
    check(is_next(other_output, b"hello world"), "tee copied something else")?;
    check(move_bytes(output, other_input, 100) == Some(11), "splice did not move all")?;
    check(is_next(other_output, b"hello world"), "splice moved something else")?;
    check(!is_ready(output, POLLIN, 0), "the data is still in the first pipe")
}

fn file_goes_to_pipe() -> Outcome {
    let name = "/tmp/SF.TXT";
    files::write(name, b"hello sendfile world");
    let file = expect(open(Name(name.as_bytes()), O_RDONLY), "file")? as i32;
    let [output, input] = new_pipe()?;
    check(send_file(input, file, None, 100) == Some(20), "not all was sent")?;
    check(is_next(output, b"hello sendfile world"), "something else was sent")?;
    let mut place = 6;
    check(send_file(input, file, Some(&mut place), 8) == Some(8) && place == 14, "the place did not move")?;
    check(is_next(output, b"sendfile"), "it began at another place")?;
    check(delete(Name(name.as_bytes())).is_some(), "the file cannot be removed")
}

fn descriptors_have_flags() -> Outcome {
    const WANTED: i32 = 9;
    let closes_at_exec = |descriptor| control(descriptor, F_GETFD, 0).map(|flags| flags == FD_CLOEXEC.into());
    let [output, input] = new_pipe()?;
    check(closes_at_exec(output) == Some(false), "the flag is set at the start")?;
    control(output, F_SETFD, FD_CLOEXEC.into());
    check(closes_at_exec(output) == Some(true), "the flag cannot be set")?;
    check(duplicate_with(output, output, 0).is_none(), "a descriptor was copied onto itself")?;
    check(duplicate_with(input, WANTED, O_CLOEXEC) == Some(WANTED as u64), "the copy has another number")?;
    check(closes_at_exec(WANTED) == Some(true), "the copy has no flag")?;
    let copy = expect(control(input, F_DUPFD, 5), "copy")? as i32;
    check(copy >= 5 && close_range(5, 20, 0).is_some(), "a range cannot be closed")?;
    check(closes_at_exec(copy).is_none(), "a descriptor in the range is still open")
}

pub fn number(descriptor: i32) -> Option<u64> {
    let mut room = [0; 8];
    (read(descriptor, &mut room) == Some(8)).then(|| u64::from_le_bytes(room))
}

fn timer_file_counts() -> Outcome {
    let once = expect(timer_file(), "timer")? as i32;
    set_timer_file(once, 80, 0);
    check(!is_ready(once, POLLIN, 0), "it is ready too early")?;
    check(is_ready(once, POLLIN, 1000) && number(once) == Some(1), "it did not run out once")?;
    check(!is_ready(once, POLLIN, 0), "it is ready after it was read")?;
    let again = expect(timer_file(), "timer")? as i32;
    set_timer_file(again, 40, 40);
    sleep_ms(170);
    check(number(again).is_some_and(|count| count >= 2), "it did not run out again")?;
    check(is_ready(again, POLLIN, 1000), "it stopped after it was read")
}

fn process_file_is_ready_at_end() -> Outcome {
    let child = start_check(|| {
        sleep_ms(200);
        true
    })?;
    let process = expect(open_process(child), "process file")? as i32;
    check(!is_ready(process, POLLIN, 0), "it is ready while the process runs")?;
    check(is_ready(process, POLLIN, 2000), "the end does not show")?;
    check(went_well(child), "the child failed")
}

fn devices_can_be_read() -> Outcome {
    let open = |name| expect(open(Name(name), O_RDONLY), "device").map(|descriptor| descriptor as i32);
    check(is_next(open(b"/dev/null")?, b""), "/dev/null has content")?;
    check(next(open(b"/proc/meminfo")?).is_some_and(|text| !text.is_empty()), "/proc/meminfo is empty")?;
    let random = open(b"/dev/urandom")?;
    let (first, second) = (next(random), next(random));
    check(first.as_ref().is_some_and(|bytes| bytes.len() == 64) && first != second, "/dev/urandom repeats")
}

fn counter_adds_up() -> Outcome {
    let counter = expect(counter_file(5, EFD_NONBLOCK), "counter")? as i32;
    check(is_ready(counter, POLLIN, 0) && number(counter) == Some(5), "it begins with another number")?;
    check(!is_ready(counter, POLLIN, 0), "it is ready at 0")?;
    write(counter, &1_u64.to_le_bytes());
    write(counter, &2_u64.to_le_bytes());
    check(number(counter) == Some(3), "it does not add")?;
    let semaphore = expect(counter_file(2, EFD_SEMAPHORE | EFD_NONBLOCK), "counter")? as i32;
    let numbers = [(); 3].map(|()| number(semaphore));
    check(numbers == [Some(1), Some(1), None], "it does not count down by one")
}

fn counter_reader_waits() -> Outcome {
    let counter = expect(counter_file(0, 0), "counter")? as i32;
    let start = uptime_ms();
    let writer = thread::spawn(64 << 10, move || {
        sleep_ms(150);
        write(counter, &7_u64.to_le_bytes());
    });
    check(number(counter) == Some(7) && uptime_ms() - start >= 100, "it did not wait for the number")?;
    check(thread::join(expect(writer, "thread")?), "the thread does not end")
}

fn pipe_has_flags_at_once() -> Outcome {
    for (flags, expected) in [(0, 0), (O_CLOEXEC, FD_CLOEXEC)] {
        let mut ends = [0; 2];
        check(pipe_with(&mut ends, flags).is_some(), "no pipe")?;
        check(ends.map(|end| control(end, F_GETFD, 0)) == [Some(expected.into()); 2], "it has other flags")?;
        check(write(ends[1], b"p2") == Some(2) && is_next(ends[0], b"p2"), "other data came")?;
    }
    Ok(())
}

fn standard_files_can_be_pipes() -> Outcome {
    const INPUT: i32 = 0;
    const OUTPUT: i32 = 1;
    let [output, input] = new_pipe()?;
    let child = start_check(|| {
        let is_changed = duplicate_to(input, OUTPUT).is_some();
        ulib::print!("through a pipe\n");
        is_changed
    })?;
    check(went_well(child), "the output cannot be a pipe")?;
    duplicate_to(output, INPUT);
    close(input);
    let mut line = [0; 64];
    let len = read_line(INPUT, &mut line).unwrap_or(0) as usize;
    check(line[..len].starts_with(b"through a pipe"), "another line came")
}

fn file_of_other_process() -> Outcome {
    files::write("/tmp/PG.TXT", b"0123456789ABCDEFGHIJ");
    let file = expect(open(Name(b"/tmp/PG.TXT"), O_RDONLY), "file")? as i32;
    let child = start_check(|| {
        sleep_ms(400);
        true
    })?;
    read(file, &mut [0; 15]);
    let process = expect(open_process(child), "process file")? as i32;
    let copy = expect(file_of_process(process, file, 0), "copy")? as i32;
    check(is_next(copy, b"FGHIJ"), "it begins at another place")?;
    check(went_well(child), "the child failed")
}

fn steps_run_together() -> Outcome {
    const NOT_OPEN: i32 = 999;
    let [output, input] = new_pipe()?;
    let (mut content, mut random, mut data) = ([0; 32], [0; 16], [0; 5]);
    let (mut unused, mut not_read) = ([0; 5], [0; 5]);
    let results = ring::run([
        (Step::Nothing, false),
        (Step::WriteFile(c"/tmp/iou.txt", b"one batch"), false),
        (Step::ReadFile(c"/tmp/iou.txt", &mut content), false),
        (Step::FillWithRandom(&mut random), false),
        (Step::Write(input, b"pipe!"), false),
        (Step::Read(output, &mut data), false),
        (Step::Write(input, b"link!"), true),
        (Step::Read(NOT_OPEN, &mut unused), true),
        (Step::Read(output, &mut not_read), true),
        (Step::Nothing, false),
        (Step::Nothing, false),
    ]);
    let results = expect(results, "results")?;
    check(content.starts_with(b"one batch\0") && &data == b"pipe!" && random != [0; 16], "other data came")?;
    check(results[1] == 9 && results[2] == 9 && results[4..7] == [5; 3], "a step failed")?;
    check(results[7..10].iter().all(|&result| result < 0), "a step ran after a failed one")?;
    check(not_read == [0; 5] && results[10] == 0, "the end of the group is elsewhere")
}
