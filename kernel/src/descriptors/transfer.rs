use alloc::sync::Arc;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use net::tcp::Read;

use super::kinds::{Caller, Kind, Outcome, Refusal, Step};
use super::sockets::Place;
use super::{Open, epoll, get};
use crate::ipc::socket;
use crate::lock::with_interrupts;
use crate::net::datagrams::{Datagram, Line};
use crate::net::stream::Stream;
use crate::net::{datagrams, sockets};
use crate::processes::Process;
use crate::signals::is_any_deliverable;
use crate::wait::Wait;
use crate::{ipc, log, task, timer};

pub const LARGEST_DATAGRAM: usize = 1472;
const DATAGRAM_WAIT_MS: u64 = 2000;
const STREAM_WAIT_MS: u64 = 300_000;

pub static NETWORK_CALLS: AtomicU64 = AtomicU64::new(0);
pub static LOGS_NETWORK: AtomicBool = AtomicBool::new(false);

/// These wait inside the network. A task that is stopped there gives nothing back, so it must not hold the open file,
/// which would then never be closed.
pub enum Slow {
    Datagrams { line: Line, to: Option<Place> },
    Stream(c_int),
    Accepted(Stream),
}

impl Slow {
    fn read(self, wait: Wait, out: &mut [u8]) -> Outcome {
        let most_ms = |ms| if wait == Wait::GiveUp { 0 } else { ms };
        match self {
            Self::Datagrams { line, .. } => receive_datagram(line, wait).map(|datagram| {
                let len = datagram.data.len().min(out.len());
                out[..len].copy_from_slice(&datagram.data[..len]);
                len
            }),
            Self::Stream(socket) => sockets::receive(socket, out, wait),
            Self::Accepted(stream) => match stream.read(out, most_ms(STREAM_WAIT_MS)) {
                Read::Data(len) => Ok(len),
                Read::End => Ok(0),
                Read::Nothing => Err(Refusal::TryAgain),
            },
        }
    }

    fn write(self, wait: Wait, data: &[u8]) -> Outcome {
        match self {
            Self::Datagrams { line, to: Some(to) } => send_to(line, to, data),
            Self::Datagrams { to: None, .. } => Err(Refusal::Failed),
            Self::Stream(socket) => sockets::send(socket, data, wait),
            Self::Accepted(stream) => sockets::send_on(stream, data, wait),
        }
    }
}

pub fn send_to(line: Line, (address, to_port): Place, data: &[u8]) -> Outcome {
    let send = || match line {
        Line::Port(port) => datagrams::send(address, to_port, port, data),
        Line::Echo(id) => datagrams::send_echo(address, id, data),
    };
    let sent = (data.len() <= LARGEST_DATAGRAM).then(send).flatten();
    sent.map(|()| data.len()).ok_or(Refusal::Failed)
}

pub fn receive_datagram(line: Line, wait: Wait) -> Result<Datagram, Refusal> {
    let (most_ms, or) = if wait == Wait::GiveUp { (0, Refusal::TryAgain) } else { (DATAGRAM_WAIT_MS, Refusal::Failed) };
    datagrams::receive(line, most_ms).ok_or(or)
}

pub fn wait_until_done(mut attempt: impl FnMut() -> Step) -> Outcome {
    loop {
        if let Step::Done(outcome) = attempt() {
            return outcome;
        }
        task::block();
    }
}

/// The file is looked up again after each wait instead of being held: a task that is stopped while it waits would keep
/// it open forever.
fn run(
    number: c_int,
    gives_up: bool,
    mut attempt: impl FnMut(&Open, Caller, usize) -> Step,
    slow: impl FnOnce(Slow, Wait) -> Outcome,
) -> Outcome {
    let process = Process::current().ok_or(Refusal::Failed)?;
    let id = get(process, number).ok_or(Refusal::Failed)?.id;
    let mut done = 0;
    let after = |done: usize, or| if done > 0 { Ok(done) } else { Err(or) };
    loop {
        let Some(open) = get(process, number).filter(|open| open.id == id) else { return after(done, Refusal::Failed) };
        let wait = if gives_up { Wait::GiveUp } else { open.wait() };
        let step = attempt(&open, Caller { process, wait }, done);
        drop(open);
        match step {
            Step::Done(Ok(len)) => return Ok(done + len),
            Step::Done(Err(refusal)) => return after(done, refusal),
            Step::Slow(place) => return with_interrupts(|| slow(place, wait)),
            Step::Blocked { moved } => done += moved,
            Step::LookAgain { .. } => {}
        }
        if wait == Wait::GiveUp {
            return after(done, Refusal::TryAgain);
        }
        match step {
            Step::LookAgain { after_ms } => task::sleep_ms(after_ms),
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
        if is_posted {
            epoll::wake_pollers(process);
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
        |open, by, _| open.kind.file().read(by, &mut slice.borrow_mut()),
        |slow, wait| slow.read(wait, &mut slice.borrow_mut()),
    );
    note(number, outcome, false)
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
    run(number, !waits, attempt, |_, _| Ok(0))
}

pub fn write_part(number: c_int, data: &[u8], waits: bool) -> Outcome {
    let outcome = run(
        number,
        !waits,
        |open, by, done| open.kind.file().write(by, &data[done..]),
        |slow, wait| slow.write(wait, data),
    );
    note(number, outcome, true)
}

pub fn copy(process: Process, to: c_int, from: c_int, mut at: Option<&mut u64>, most: usize) -> Outcome {
    let mut part = [0; 4096];
    let mut total = 0;
    while total < most {
        let part = &mut part[..(most - total).min(4096)];
        let len = match &mut at {
            Some(at) => {
                let open = get(process, from).ok_or(Refusal::Failed)?;
                let Kind::File(file) = &open.kind else { return Err(Refusal::Failed) };
                let len = file.read_at(**at, part).unwrap_or(0);
                **at += len as u64;
                len
            }
            None => read(from, part).unwrap_or(0),
        };
        if len == 0 {
            break;
        }
        match write(to, &part[..len]) {
            Ok(written) => total += written,
            Err(refusal) if total == 0 => return Err(refusal),
            Err(_) => break,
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
