use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use super::file::Seek;
use super::kinds::{Caller, FAILED, Kind, Outcome, Refusal, Step};
use super::sockets;
use super::{Open, get};
use crate::ipc::mailbox::Message;
use crate::ipc::socket;
use crate::lock::with_interrupts;
use crate::net::Place;
use crate::net::datagrams::{Datagram, Inbox, Line, Taken};
use crate::net::stream::Stream;
use crate::net::{datagrams, sockets as streams};
use crate::processes::Process;
use crate::signals::is_any_deliverable;
use crate::timer::Deadline;
use crate::wait::Wait;
use crate::{ipc, log, task, timer};

pub use net::wire::LARGEST_DATAGRAM;
use net::wire::Marks;

const DATAGRAM_WAIT_MS: u64 = 2000;
const STREAM_WAIT_MS: u64 = 300_000;

pub static NETWORK_CALLS: AtomicU64 = AtomicU64::new(0);
pub static LOGS_NETWORK: AtomicBool = AtomicBool::new(false);

/// These wait inside the network. A task that is stopped there gives nothing back, so it must not hold the open file,
/// which would then never be closed.
#[derive(Clone, Copy)]
pub enum Slow {
    Datagrams { inbox: Inbox, to: Option<(Place, Marks)> },
    Stream(c_int),
    Accepted(Stream),
}

/// A system call of Linux waits as long as its socket says. The programs of this system have limits of their own.
#[derive(Clone, Copy)]
struct Patience {
    wait: Wait,
    limit_ms: Option<u64>,
}

impl Patience {
    fn ms(self, usual: u64) -> u64 {
        if self.wait == Wait::GiveUp { 0 } else { self.limit_ms.unwrap_or(usual) }
    }

    fn datagram(self, inbox: Inbox, stays: bool) -> Result<Datagram, Refusal> {
        let is_usual = self.wait != Wait::GiveUp && self.limit_ms.is_none();
        let or = if is_usual { Refusal::Failed } else { Refusal::TryAgain };
        match datagrams::take(inbox, self.ms(DATAGRAM_WAIT_MS), stays).ok_or(or)? {
            Taken::Datagram(datagram) => Ok(datagram),
            Taken::Refusal => Err(Refusal::NobodyThere),
        }
    }
}

impl Slow {
    fn read(self, by: Patience, stays: bool, out: &mut [u8]) -> Outcome {
        match self {
            Self::Datagrams { inbox, .. } => by.datagram(inbox, stays).map(|datagram| {
                let len = datagram.data.len().min(out.len());
                out[..len].copy_from_slice(&datagram.data[..len]);
                len
            }),
            Self::Stream(socket) => streams::receive(socket, out, by.wait, by.limit_ms, stays),
            Self::Accepted(stream) => streams::receive_on(stream, out, by.ms(STREAM_WAIT_MS), stays),
        }
    }

    fn write(self, wait: Wait, data: &[u8]) -> Outcome {
        match self {
            Self::Datagrams { inbox, to: Some((to, marks)) } => send_to(inbox, to, marks, data),
            Self::Datagrams { to: None, .. } => Err(Refusal::Failed),
            Self::Stream(socket) => streams::send(socket, data, wait),
            Self::Accepted(stream) => streams::send_on(stream, data, wait),
        }
    }
}

pub fn send_to(from: Inbox, (address, to_port): Place, marks: Marks, data: &[u8]) -> Outcome {
    let send = || match from.line {
        Line::Port(port) => datagrams::send_with(marks, (address, to_port), port, data),
        Line::Echo(id) => datagrams::send_echo(marks, address, id, data),
    };
    if data.len() > LARGEST_DATAGRAM {
        return Err(Refusal::TooLong);
    }
    if datagrams::take_refusal(from) {
        return Err(Refusal::NobodyThere);
    }
    send().map(|()| data.len()).ok_or(Refusal::Failed)
}

pub fn wait_until_done(mut attempt: impl FnMut() -> Step) -> Outcome {
    loop {
        if let Step::Done(outcome) = attempt() {
            return outcome;
        }
        task::block();
    }
}

fn limit_of(open: &Open, is_write: bool) -> Option<u64> {
    match &open.kind {
        Kind::Socket(socket) => socket.options.lock().longest_wait_ms(is_write),
        _ => None,
    }
}

/// The file is looked up again after each wait instead of being held: a task that is stopped while it waits would keep
/// it open forever.
fn run(
    number: c_int,
    gives_up: bool,
    is_write: bool,
    mut attempt: impl FnMut(&Open, Caller, usize) -> Step,
    mut slow: impl FnMut(Slow, Patience) -> Outcome,
) -> Outcome {
    const TURN_MS: u64 = 60_000;
    let process = Process::current().ok_or(Refusal::Failed)?;
    let first = get(process, number).ok_or(Refusal::Failed)?;
    let (id, end) = (first.id, limit_of(&first, is_write).map(Deadline::after_ms));
    drop(first);
    let mut done = 0;
    let after = |done: usize, or| if done > 0 { Ok(done) } else { Err(or) };
    loop {
        let Some(open) = get(process, number).filter(|open| open.id == id) else { return after(done, Refusal::Failed) };
        let wait = if gives_up { Wait::GiveUp } else { open.wait() };
        let step = attempt(&open, Caller { process, wait }, done);
        drop(open);
        let left_ms = end.map(Deadline::left_ms);
        match step {
            Step::Done(Ok(len)) => return Ok(done + len),
            Step::Done(Err(refusal)) => return after(done, refusal),
            Step::Slow(place) => {
                let limit_ms = process.is_linux().then(|| left_ms.unwrap_or(TURN_MS).min(TURN_MS));
                let outcome = with_interrupts(|| slow(place, Patience { wait, limit_ms }));
                if outcome != Err(Refusal::TryAgain) || limit_ms.is_none() {
                    return outcome;
                }
            }
            Step::Blocked { moved } => done += moved,
            Step::LookAgain { .. } | Step::Hearing { .. } => {}
        }
        if wait == Wait::GiveUp || left_ms == Some(0) {
            return after(done, Refusal::TryAgain);
        }
        match (step, left_ms) {
            (Step::Slow(_), _) => {}
            (Step::LookAgain { after_ms }, _) => task::sleep_ms(after_ms),
            (Step::Hearing { again }, _) => {
                let next = again.next_look(0);
                task::sleep_until(end.map_or(next, |end| end.min(next)));
            }
            (_, Some(left_ms)) => task::sleep_until_woken(left_ms),
            _ => task::block(),
        }
        if process.is_ending() {
            return after(done, Refusal::Failed);
        }
        if process.is_linux() && is_any_deliverable() {
            return after(done, Refusal::Interrupted);
        }
    }
}

fn note(number: c_int, outcome: Outcome, is_write: bool) -> Outcome {
    let moved = outcome.is_ok_and(|len| len > 0);
    if let Some((process, open)) = Process::current().and_then(|process| Some((process, get(process, number)?))) {
        if matches!(&open.kind, Kind::Socket(socket) if socket.stream().is_some()) {
            NETWORK_CALLS.fetch_add(1, Relaxed);
        }
        let file = open.kind.file();
        let is_posted = moved && is_write && matches!(open.kind, Kind::Event(_));
        let is_used_up = || if is_write { !file.can_write(process) } else { !file.can_read(process) };
        if is_posted || moved && Arc::weak_count(&open) > 0 && is_used_up() {
            open.note_change();
        }
        trace(process, number, &open, outcome, is_write);
    }
    outcome
}

fn trace(process: Process, number: c_int, open: &Open, outcome: Outcome, is_write: bool) {
    if !LOGS_NETWORK.load(Relaxed) || !matches!(open.kind, Kind::Socket(_)) {
        return;
    }
    let what = if is_write { "send" } else { "recv" };
    log!("[nettrace] t={}ms pid {} fd {number} {what} -> {outcome:?}", timer::ms(), process.id());
}

pub fn read(number: c_int, out: &mut [u8]) -> Outcome {
    read_unless(number, out, false)
}

pub fn read_now(number: c_int, out: &mut [u8]) -> Outcome {
    read_unless(number, out, true)
}

pub fn read_part(number: c_int, out: &mut [u8], waits: bool) -> Outcome {
    if waits { read(number, out) } else { read_now(number, out) }
}

fn read_unless(number: c_int, out: &mut [u8], gives_up: bool) -> Outcome {
    let slice = core::cell::RefCell::new(out);
    let outcome = run(
        number,
        gives_up,
        false,
        |open, by, _| open.kind.file().read(by, &mut slice.borrow_mut()),
        |slow, by| slow.read(by, false, &mut slice.borrow_mut()),
    );
    note(number, outcome, false)
}

pub fn look(number: c_int, out: &mut [u8], waits: bool) -> Outcome {
    let slice = core::cell::RefCell::new(out);
    let attempt = |open: &Open, by: Caller, _| match &open.kind {
        Kind::Socket(socket) => socket.look(by, &mut slice.borrow_mut()),
        _ => FAILED,
    };
    run(number, !waits, false, attempt, |slow, by| slow.read(by, true, &mut slice.borrow_mut()))
}

pub fn receive_datagram(number: c_int, waits: bool, stays: bool) -> Result<Datagram, Refusal> {
    const UNTIL_BOUND_MS: u64 = 50;
    let mut found = None;
    let attempt = |open: &Open, _: Caller, _| match &open.kind {
        Kind::Socket(socket) => socket.inbox().map_or(Step::LookAgain { after_ms: UNTIL_BOUND_MS }, |inbox| {
            Step::Slow(Slow::Datagrams { inbox, to: None })
        }),
        _ => FAILED,
    };
    let slow = |slow, by: Patience| {
        let Slow::Datagrams { inbox, .. } = slow else { return Err(Refusal::Failed) };
        let datagram = by.datagram(inbox, stays)?;
        let len = datagram.data.len();
        found = Some(datagram);
        Ok(len)
    };
    run(number, !waits, false, attempt, slow)?;
    found.ok_or(Refusal::Failed)
}

pub fn write(number: c_int, data: &[u8]) -> Outcome {
    write_part(number, data, true)
}

pub fn wait_for_room(number: c_int, len: usize, files: usize, waits: bool) -> Outcome {
    let attempt = |open: &Open, by: Caller, _| match &open.kind {
        Kind::Socket(socket) => match socket.local_end() {
            Some(end) => socket::wait_for_room(end, len, files, by.wait),
            None => Step::Done(Ok(0)),
        },
        _ => Step::Done(Ok(0)),
    };
    run(number, !waits, true, attempt, |_, _| Ok(0))
}

pub fn write_part(number: c_int, data: &[u8], waits: bool) -> Outcome {
    let outcome = run(
        number,
        !waits,
        true,
        |open, by, done| open.kind.file().write(by, &data[done..]),
        |slow, by| slow.write(by.wait, data),
    );
    note(number, outcome, true)
}

fn on_mailbox(open: &Open, run: impl FnOnce(u32) -> Step) -> Step {
    match &open.kind {
        Kind::Socket(socket) => socket.mailbox().map_or(FAILED, run),
        _ => FAILED,
    }
}

pub fn receive_message(number: c_int, stays: bool, waits: bool) -> Result<Message, Refusal> {
    let mut message = None;
    let attempt = |open: &Open, by: Caller, _| {
        on_mailbox(open, |mailbox| sockets::receive_message(mailbox, stays, by.wait, &mut message))
    };
    let outcome = run(number, !waits, false, attempt, |_, _| Err(Refusal::Failed));
    note(number, outcome, false)?;
    Ok(message.unwrap_or_default())
}

pub fn send_message(number: c_int, to: Option<&[u8]>, message: Message, waits: bool) -> Outcome {
    let mut message = Some(message);
    let attempt =
        |open: &Open, by: Caller, _| on_mailbox(open, |mailbox| sockets::send_message(mailbox, to, &mut message, by));
    let outcome = run(number, !waits, true, attempt, |_, _| Err(Refusal::Failed));
    note(number, outcome, true)
}

pub fn copy(process: Process, to: c_int, from: c_int, mut at: Option<&mut u64>, most: usize) -> Outcome {
    const FROM_HERE: c_int = 1;
    const PART: usize = 64 << 10;
    let mut room = Vec::new();
    room.try_reserve_exact(most.min(PART)).map_err(|_| Refusal::IsFull)?;
    room.resize(most.min(PART), 0);
    let open = get(process, from).ok_or(Refusal::Failed)?;
    let read_at = |at, part: &mut [u8]| match &open.kind {
        Kind::File(file) => file.read_at(at, part),
        Kind::Memory(file) => Some(file.file().read(at, part)),
        _ => None,
    };
    let mut total = 0;
    while total < most && !process.is_killed() {
        let part = &mut room[..(most - total).min(PART)];
        let len = match &at {
            Some(at) => read_at(**at, part).ok_or(Refusal::Failed),
            None => read(from, part),
        };
        let len = match len {
            Ok(len @ 1..) => len,
            Err(refusal) if total == 0 => return Err(refusal),
            _ => break,
        };
        let written = write(to, &part[..len]);
        let moved = written.unwrap_or(0);
        let too_far = moved as i64 - len as i64;
        match (&mut at, &open.kind) {
            (Some(at), _) => **at += moved as u64,
            (None, Kind::File(file)) => _ = file.seek(too_far, FROM_HERE),
            (None, Kind::Memory(file)) => _ = file.seek(too_far, FROM_HERE),
            _ => {}
        }
        total += moved;
        match written {
            Err(refusal) if total == 0 => return Err(refusal),
            Ok(moved) if moved == len => {}
            _ => break,
        }
    }
    Ok(total)
}

pub fn move_between_pipes(process: Process, from: c_int, to: c_int, most: usize, removes: bool) -> Option<usize> {
    let end = |number, writes| match &get(process, number)?.kind {
        Kind::Pipe(pipe) => pipe.end_to(writes),
        _ => None,
    };
    ipc::pipe::move_bytes(end(from, false)?, end(to, true)?, most, removes)
}
