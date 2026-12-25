use core::ffi::{c_char, c_int, c_long, c_uint};
use core::sync::atomic::AtomicU64;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Mutex;

use testkit::{Fold, Recording, Rng};

use super::board::{COUNTERS, FLAGS, MAILBOXES};
use super::file_lock::*;
use super::queue::*;
use super::semaphore::*;
use super::socket::*;
use super::system_v::*;
use super::terminal::*;
use super::{board, file_lock, named_pipe, pipe, queue, semaphore, socket, system_v, terminal, watch};
use crate::bindings::sembuf;
use crate::descriptors::{Step, programs::read_terminal};
use crate::processes::{self, Process};
use crate::signals::Signal;
use crate::task::{self, WouldWait};
use crate::wait::Wait;

static CALLS: Mutex<Vec<c_int>> = Mutex::new(Vec::new());

#[unsafe(no_mangle)]
static g_claude_exec_ms: AtomicU64 = AtomicU64::new(0);

fn note(numbers: &[c_int]) {
    CALLS.lock().expect("the calls").extend(numbers);
}

pub fn send_to_group(group: c_int, signal: Signal) -> usize {
    note(&[group, signal.number()]);
    0
}

struct Machine {
    running: processes::tests::Running,
    programs: [Process; 3],
    rng: Rng,
    fold: Fold,
    data: Vec<u8>,
    out: Vec<u8>,
}

impl Machine {
    fn number(&mut self, limit: u32) -> c_int {
        self.rng.below(limit) as c_int - 1
    }

    fn result(&mut self, value: impl Into<i64>) {
        for call in core::mem::take(&mut *CALLS.lock().expect("the calls")) {
            self.fold.number(call);
        }
        self.fold.number(value);
    }

    fn numbers<T: Copy + Into<i64>>(&mut self, values: &[T], size: usize) {
        let bytes: Vec<u8> = values.iter().flat_map(|&value| value.into().to_le_bytes()[..size].to_vec()).collect();
        self.fold.bytes(&bytes);
    }

    fn read(&mut self, len: impl Into<i64>) {
        let len = len.into();
        self.result(len);
        if len > 0 {
            self.fold.bytes(&self.out[..len as usize]);
        }
    }

    fn read_step(&mut self, len: usize, wait: Wait, read: impl FnOnce(&mut [u8]) -> Step) {
        let step = read(&mut self.out[..len]);
        self.read(code(step, wait));
    }

    /// # Safety
    /// Each buffer passed on is as large as the size passed with it.
    unsafe fn step(&mut self) {
        const NAMES: [&core::ffi::CStr; 4] = [c"", c"/run/a", c"/run/b", c"/long/er/name"];
        let process = self.programs[self.rng.below(3)];
        self.running.run_as(process);
        let kind = self.rng.below(40);
        let (a, b) = (self.number(6), self.number(4));
        let len = if self.rng.below(4) != 0 { self.rng.below(300) } else { self.rng.below(8000) };
        let (which, nb) = (self.rng.below(4) as c_int, self.rng.below(2) as c_int);
        for _ in 0..16 {
            let at = self.rng.below(self.data.len() as u32);
            self.data[at] = self.rng.byte();
        }
        let path = NAMES[self.rng.below(4)];
        let (name, path) = (path.to_bytes(), path.as_ptr());
        let program = process.id();
        let (data, out) = (self.data.as_mut_ptr(), self.out.as_mut_ptr());
        let (size, count) = (len as u64, len as c_int);
        let (index, other) = (a as usize, b as usize);
        let wait = if nb != 0 { Wait::GiveUp } else { Wait::Join };
        // SAFETY: passed on to the caller. The names are C strings.
        unsafe {
            match kind {
                0 => self.result(or_failed(pipe::new(false))),
                1 => pipe::open_end(index, nb != 0),
                2 => pipe::close_end(index, nb != 0),
                3 | 4 => {
                    let step = pipe::write(index, &self.data[..len], wait);
                    self.result(code(step, wait));
                }
                5 | 6 => self.read_step(len, Wait::Join, |out| pipe::read(index, out, Wait::Join)),
                7 => self.result(or_failed(pipe::move_bytes(index, other, len, nb != 0))),
                8 => {
                    self.result(or_failed(pipe::unread(index)));
                    self.result(pipe::can_read(index));
                    self.result(pipe::can_write(index));
                }
                9 if nb != 0 => self.result(status(named_pipe::make(name))),
                9 => self.result(or_failed(named_pipe::find(name))),
                10 => self.result(unix_listen(path)),
                11 => self.result(socket::connect(name).unwrap_or(-1)),
                12 => self.result(if nb != 0 { unix_accept(b) } else { unix_accept_nb(b) }),
                13 => {
                    let ends = socket::pair();
                    self.result(status(ends.map(|_| ())));
                    self.numbers(&ends.unwrap_or_default(), 4);
                }
                14 | 15 => self.result(unix_send_ex(a, data.cast(), size, nb)),
                16 | 17 => self.read(unix_recv(a, out.cast(), size)),
                18 if which != 0 => self.result(unix_close(a)),
                19 => self.result(unix_shutdown(a, which)),
                20 => {
                    self.result(socket::can_read(a));
                    self.result(socket::can_write(a));
                    self.result(or_failed(socket::unread(a)));
                    self.result(or_failed(socket::room_to_write(a)));
                    self.result(unix_peer_pid(a));
                    self.result(unix_pending(b));
                }
                21 if which == 0 => self.result(unix_unlisten(b)),
                22 => self.result(or_failed(socket::wait_for_any(&[a, b, which]))),
                23 => self.result(terminal::open().unwrap_or(-1)),
                24 | 25 => {
                    for _ in 0..40 {
                        let at = self.rng.below(300);
                        self.data[at] = b"\x03\x04\x08\x15\x7F\nab"[self.rng.below(8)];
                    }
                    self.result(or_failed(terminal::write(a, &self.data[..len])));
                }
                26 => {
                    let read = or_failed(read_terminal(a, &mut self.out[..len]));
                    self.read(read);
                }
                27 => {
                    let command = self.number(7);
                    let value = self.rng.below(12) as c_int;
                    self.result(terminal::control(a, command, value));
                }
                28 => match (which, nb) {
                    (0, _) => terminal::give_away(a),
                    (1, _) => self.result(status(terminal::open_program_side(other).map(|_| ()))),
                    (_, 0) => release_of(program),
                    _ => self.result(status(terminal::close(a).then_some(()))),
                },
                29 => {
                    self.result(terminal::can_read(a));
                    self.result(terminal::can_write(a));
                    self.result(or_failed(terminal::unread(a)));
                }
                30 => {
                    if nb != 0 {
                        self.result(or_failed(board::write(&MAILBOXES, name, &self.data[..len])));
                    } else {
                        let read = or_failed(board::read(&MAILBOXES, name, &mut self.out[..len]));
                        self.read(read);
                    }
                    self.result(board::is_ready(&MAILBOXES, name));
                }
                31 => {
                    if nb != 0 {
                        self.result(or_failed(board::write(&COUNTERS, name, &b"12345678"[..which as usize])));
                    } else {
                        let read = if len < 2 { None } else { board::read(&COUNTERS, name, &mut self.out[..len]) };
                        self.read(or_failed(read));
                    }
                    self.result(board::is_ready(&COUNTERS, name));
                }
                32 => {
                    if nb != 0 {
                        self.result(or_failed(board::write(&FLAGS, name, &b"87654321"[..which as usize])));
                    } else {
                        let read = if len < 2 { None } else { board::read(&FLAGS, name, &mut self.out[..len]) };
                        self.read(or_failed(read));
                    }
                    self.result(board::is_ready(&FLAGS, name));
                }
                33 => match which {
                    0 => self.result(status(queue::unlink(name))),
                    1 => {
                        let before = queue::settings(a).map(|[does_not_wait, ..]| does_not_wait);
                        self.result(status(queue::set_waiting(a, nb == 0)));
                        self.result(before.unwrap_or(0));
                    }
                    _ => {
                        let most = self.number(20);
                        let longest = self.number(200);
                        self.result(or_failed(queue::open(name, most, longest)));
                    }
                },
                34 => {
                    let mut priority = 0;
                    if nb != 0 {
                        self.result(queue::send(a, &self.data[..len], which as u32));
                    } else {
                        let received = queue::receive(a, &mut self.out[..len]);
                        priority = received.map_or(0, |(_, priority)| priority);
                        self.read(or_failed(received.map(|(len, _)| len)));
                    }
                    self.result(priority);
                    let settings = queue::settings(a);
                    self.result(status(settings.map(|_| ())));
                    self.numbers(&settings.unwrap_or_default(), 8);
                }
                35 => {
                    let mut value = 0;
                    let result = match (which, nb) {
                        (0, 0) => status(semaphore::unlink(name)) as c_int,
                        (0, _) => or_failed(semaphore::open(name, 8 | (count & 128), (a + 1) as u32)) as c_int,
                        (1, 0) => semaphore::close(a),
                        (1, _) => post(a),
                        (2, _) => try_wait(a),
                        _ => {
                            let found = semaphore::value(a);
                            value = found.unwrap_or(0) as c_int;
                            status(found.map(|_| ())) as c_int
                        }
                    };
                    self.result(result);
                    self.result(value);
                }
                36 => {
                    let first = self.number(4) as i16;
                    let second = self.number(3) as i16;
                    let changes = [
                        sembuf { sem_num: which as i16, sem_op: first, sem_flg: 0x800 },
                        sembuf { sem_num: b as i16, sem_op: second, sem_flg: 0x800 },
                    ];
                    let result = match which {
                        0 => semget(a + 1, b + 3, if nb != 0 { 0x200 } else { 0 }),
                        1 | 2 => system_v::change_set(a, &changes[..1 + nb as usize]),
                        _ => {
                            let command = if nb != 0 { 12 } else { self.rng.below(5) as c_int * 4 };
                            semctl(a, b, command, count)
                        }
                    };
                    self.result(result);
                }
                37 => {
                    let mut kind = 0;
                    match which {
                        0 if nb != 0 => self.result(msgget(a + 1, 0x200)),
                        0 => self.result(if len < 20 { msgctl(a, 0) } else { 0 }),
                        1 => self.result(system_v::send(a, (1 + b).into(), &self.data[..len], 0x800)),
                        _ => {
                            let message = system_v::receive(a, (b - 1).into(), 0x800);
                            let read = message.map(|message| {
                                let len = message.bytes.len().min(len);
                                self.out[..len].copy_from_slice(&message.bytes[..len]);
                                kind = message.kind;
                                len
                            });
                            self.read(or_failed(read));
                        }
                    }
                    self.result(kind);
                    let create = if which != 0 { 0x200 } else { 0 };
                    self.result(if nb != 0 { shmget(a + 1, size, create) } else { shmctl(a, which) });
                }
                38 => {
                    match (which, nb) {
                        (0, 0) => {
                            let id = watch::add(index, name, len as u32);
                            self.result(id.unwrap_or(-1));
                        }
                        (0, _) => self.result(or_failed(watch::new())),
                        (1, _) => self.result(status(watch::remove(index, b))),
                        (2, _) => watch::note(b"wdmrlx"[(a + 1) as usize], b"/run/a/file"),
                        (_, 0) if len % 3 == 0 => watch::end(index),
                        (_, 0) => {}
                        _ => {
                            let read = watch::read(index, &mut self.out[..len]);
                            self.read(or_failed(read));
                        }
                    }
                    let waiting = watch::unread(index);
                    self.result(waiting.is_some_and(|len| len > 0));
                    self.result(or_failed(waiting));
                }
                39 => {
                    let (mut s, mut at): ([c_int; 2], [c_long; 2]) = ([0; 2], [0; 2]);
                    let (start, length) = (c_long::from(a * 10), c_long::from(b * 10));
                    match which {
                        0 => self.result(status(lock_file(name, program, 1 << (len % 4) | (count & 4)).then_some(()))),
                        1 | 2 => {
                            let range = Range { start, len: length };
                            self.result(status(lock_range(name, program, count % 3, range, nb != 0).then_some(())));
                        }
                        _ if len % 4 == 0 => flock_release_pid(program),
                        _ => {
                            let found = find_conflict(name, program, count % 2, Range { start, len: length });
                            if let Some((owner, kind, range)) = &found {
                                (s, at) = ([*owner, *kind], [range.start, range.len]);
                            }
                            self.result(c_int::from(found.is_some()));
                        }
                    }
                    self.numbers(&s, 4);
                    self.numbers(&at, 8);
                }
                _ => {}
            }
        }
    }
}

type Print = fn(&mut String) -> core::fmt::Result;

fn code(step: Step, wait: Wait) -> i64 {
    const TRY_AGAIN: i64 = -11;
    match step {
        Step::Done(outcome) => outcome.map_or(-1, |len| len as i64),
        Step::Blocked { moved } if wait == Wait::GiveUp => {
            if moved > 0 {
                moved as i64
            } else {
                TRY_AGAIN
            }
        }
        _ => std::panic::panic_any(WouldWait),
    }
}

fn status(done: Option<()>) -> i64 {
    done.map_or(-1, |()| 0)
}

fn or_failed(len: Option<usize>) -> i64 {
    len.map_or(-1, |len| len as i64)
}

#[test]
fn programs_exchange_data_as_they_did_through_the_c() {
    let _turn = crate::cpu::TEST_TURN.lock();
    std::panic::set_hook(Box::new(|info| {
        if !info.payload().is::<WouldWait>() {
            eprintln!("{info}");
        }
    }));
    CALLS.lock().expect("the calls").clear();
    let mut recording = Recording::open("ipc");
    let programs = [11, 12, 13].map(processes::tests::start);
    let running = processes::tests::Running::new();
    let mut machine = Machine {
        running,
        programs,
        rng: Rng::new(37),
        fold: Fold::default(),
        data: vec![0; 8000],
        out: vec![0; 8000],
    };
    for round in 0..40 {
        for _ in 0..1000 {
            // SAFETY: both buffers hold 8,000 bytes, and no size is larger.
            if let Err(stopped) = catch_unwind(AssertUnwindSafe(|| unsafe { machine.step() })) {
                if !stopped.is::<WouldWait>() {
                    resume_unwind(stopped);
                }
                machine.result(-999);
            }
            super::forget(task::current());
        }
        let prints: [Print; 9] = [
            socket::print,
            board::print_mailboxes,
            board::print_counters,
            board::print_flags,
            file_lock::print,
            system_v::print_sets,
            system_v::print_queues,
            system_v::print_segments,
            queue::print,
        ];
        for print_all in prints {
            let mut text = String::new();
            print_all(&mut text).unwrap();
            machine.fold.bytes(text.as_bytes());
        }
        recording.check_fold(&format!("round {round}"), &mut machine.fold);
    }
    recording.finish();
    give_everything_back();
    machine.programs.into_iter().for_each(processes::tests::end);
}

/// Random operations leave the tables nearly full, and other tests use them too.
fn give_everything_back() {
    const MOST: c_int = 64;
    const MOST_REFERENCES: usize = 100;
    const REMOVE: c_int = 0;
    for number in 0..MOST {
        for _ in 0..MOST_REFERENCES {
            unix_close(number);
            pipe::close_end(number as usize, false);
            pipe::close_end(number as usize, true);
        }
        watch::end(number as usize);
        unix_unlisten(number);
        semctl(number, 0, REMOVE, 0);
        msgctl(number, REMOVE);
    }
}
