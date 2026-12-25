use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use capi::export;
use capi::memory::{slice, slice_mut};

use super::ring::Ring;
use super::{Name, bytes};
use crate::bindings::app_current_pid;
use crate::descriptors::{self, FAILED, Open, Outcome, Refusal, Step};
use crate::lock::Lock;
use crate::log;
use crate::task::Task;
use crate::wait::{Wait, Waiters, wait_once};

const LISTENERS: usize = 32;
const CONNECTIONS: usize = 128;
pub const ROOM: usize = 65535;
const MOST_FILES: usize = 1024;
const MOST_WATCHED: usize = 16;
const STOP_WRITING: c_int = 1;
const STOP_BOTH: c_int = 2;

type Path = Name<127>;

#[unsafe(no_mangle)]
static g_unix_verbose: AtomicI32 = AtomicI32::new(0);

struct Side {
    incoming: Ring<ROOM>,
    files: VecDeque<Arc<Open>>,
    program: c_int,
    is_closed: bool,
    has_stopped_writing: bool,
    readers: Waiters,
    writers: Waiters,
}

impl Side {
    fn new(program: c_int) -> Self {
        Self {
            incoming: Ring::new(),
            files: VecDeque::new(),
            program,
            is_closed: false,
            has_stopped_writing: false,
            readers: Waiters::new(),
            writers: Waiters::new(),
        }
    }

    fn writes_no_more(&self) -> bool {
        self.is_closed || self.has_stopped_writing
    }
}

type Connection = [Side; 2];

struct Listener {
    path: Path,
    pending: VecDeque<usize>,
    waiting: Waiters,
}

struct Sockets {
    listeners: [Option<Listener>; LISTENERS],
    connections: [Option<Connection>; CONNECTIONS],
}

static ALL: Lock<Sockets> =
    Lock::new(Sockets { listeners: [const { None }; LISTENERS], connections: [const { None }; CONNECTIONS] });

/// The number that programs hold: twice the connection's number, plus one on the side that accepted it.
#[derive(Clone, Copy)]
struct End {
    connection: usize,
    side: usize,
}

impl End {
    fn from_number(number: c_int) -> Option<Self> {
        let number = usize::try_from(number).ok()?;
        Some(Self { connection: number / 2, side: number % 2 })
    }

    fn number(self) -> c_int {
        (self.connection * 2 + self.side) as c_int
    }
}

impl Sockets {
    fn sides(&mut self, end: End) -> Option<(&mut Side, &mut Side)> {
        let [first, second] = self.connections.get_mut(end.connection)?.as_mut()?;
        Some(if end.side == 0 { (first, second) } else { (second, first) })
    }

    fn connect(&mut self, programs: [c_int; 2]) -> Option<usize> {
        let slot = self.connections.iter().position(Option::is_none)?;
        self.connections[slot] = Some(programs.map(Side::new));
        Some(slot)
    }

    fn room_for_files(&self) -> usize {
        let sides = self.connections.iter().flatten().flatten();
        MOST_FILES - sides.map(|side| side.files.len()).sum::<usize>()
    }

    fn can_read(&mut self, end: End) -> bool {
        self.sides(end).is_some_and(|(own, peer)| !own.incoming.is_empty() || peer.writes_no_more())
    }
}

fn this_program() -> c_int {
    // SAFETY: only reads which program runs this.
    unsafe { app_current_pid() }
}

fn with<T>(number: c_int, or: T, work: impl FnOnce(&mut Side, &mut Side) -> T) -> T {
    let mut all = ALL.lock();
    let sides = End::from_number(number).and_then(|end| all.sides(end));
    sides.map_or(or, |(own, peer)| work(own, peer))
}

pub fn forget(task: *mut Task) {
    let mut all = ALL.lock();
    all.listeners.iter_mut().flatten().for_each(|listener| listener.waiting.forget(task));
    for side in all.connections.iter_mut().flatten().flatten() {
        side.readers.forget(task);
        side.writers.forget(task);
    }
}

pub fn listen(path: &[u8]) -> Option<usize> {
    let path = Path::whole(path)?;
    let mut all = ALL.lock();
    if let Some(known) = all.listeners.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.path == path)) {
        return Some(known);
    }
    let slot = all.listeners.iter().position(Option::is_none)?;
    all.listeners[slot] = Some(Listener { path, pending: VecDeque::new(), waiting: Waiters::new() });
    Some(slot)
}

pub fn stop_listening(index: usize) -> Option<()> {
    let mut all = ALL.lock();
    let mut listener = all.listeners.get_mut(index)?.take()?;
    for connection in listener.pending {
        if let Some((accepted, asked)) = all.sides(End { connection, side: 1 }) {
            accepted.is_closed = true;
            asked.readers.wake();
        }
    }
    listener.waiting.wake();
    Some(())
}

pub fn connect(path: &[u8]) -> Option<c_int> {
    let path = Path::whole(path)?;
    let program = this_program();
    let mut all = ALL.lock();
    let listener = all.listeners.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.path == path))?;
    all.listeners[listener].as_mut()?.pending.try_reserve(1).ok()?;
    let connection = all.connect([program, 0])?;
    let listener = all.listeners[listener].as_mut()?;
    listener.pending.push_back(connection);
    listener.waiting.wake();
    Some(End { connection, side: 0 }.number())
}

fn accept(index: usize) -> Option<End> {
    let program = this_program();
    wait_once(&ALL, |all, may_wait| {
        let Some(listener) = all.listeners.get_mut(index).and_then(Option::as_mut) else { return Some(None) };
        listener.waiting.leave();
        let Some(connection) = listener.pending.pop_front() else {
            listener.waiting.join_if(may_wait);
            return None;
        };
        let end = End { connection, side: 1 };
        if let Some((own, _)) = all.sides(end) {
            own.program = program;
        }
        Some(Some(end))
    })?
}

pub fn send(number: c_int, bytes: &[u8], wait: Wait) -> Step {
    if bytes.is_empty() {
        return Step::Done(Ok(0));
    }
    let step = with(number, FAILED, |own, peer| {
        own.writers.leave();
        if peer.is_closed || own.has_stopped_writing {
            return Step::Done(Err(Refusal::PeerIsGone));
        }
        let len = peer.incoming.put(bytes);
        if len > 0 {
            peer.readers.wake();
            return Step::Done(Ok(len));
        }
        own.writers.join_if(wait);
        Step::Blocked { moved: 0 }
    });
    if let Step::Done(Ok(1..)) = step {
        descriptors::note_local_ready(number ^ 1);
    }
    step
}

pub fn receive(number: c_int, out: &mut [u8], wait: Wait) -> Step {
    with(number, FAILED, |own, peer| {
        own.readers.leave();
        if own.is_closed {
            return FAILED;
        }
        if !own.incoming.is_empty() {
            let len = own.incoming.take(out);
            if len > 0 {
                peer.writers.wake();
            }
            return Step::Done(Ok(len));
        }
        if peer.writes_no_more() {
            if g_unix_verbose.load(Relaxed) != 0 {
                log!("[usock] recv(ep {number}) EOF: closed={} stopped={}", peer.is_closed, peer.has_stopped_writing);
            }
            return Step::Done(Ok(0));
        }
        own.readers.join_if(wait);
        Step::Blocked { moved: 0 }
    })
}

pub fn send_file(number: c_int, file: Arc<Open>) -> Option<()> {
    let mut all = ALL.lock();
    if all.room_for_files() == 0 {
        return None;
    }
    let (_, peer) = all.sides(End::from_number(number)?)?;
    peer.files.try_reserve(1).ok()?;
    peer.files.push_back(file);
    Some(())
}

pub fn receive_file(number: c_int) -> Option<Arc<Open>> {
    with(number, None, |own, _| own.files.pop_front())
}

pub fn put_file_back(number: c_int, file: Arc<Open>) {
    with(number, (), |own, _| own.files.push_front(file));
}

pub fn has_file(number: c_int) -> bool {
    with(number, false, |own, _| !own.files.is_empty())
}

pub fn room_for_files() -> usize {
    ALL.lock().room_for_files()
}

pub fn stop_writing(number: c_int) -> Option<()> {
    with(number, None, |own, peer| {
        own.has_stopped_writing = true;
        peer.readers.wake();
        own.writers.wake();
        peer.writers.wake();
        Some(())
    })
}

/// The files that are still on their way are closed after the lock is free, because one of them can be a socket too.
pub fn close(number: c_int) -> Option<()> {
    let end = End::from_number(number)?;
    let mut all = ALL.lock();
    let (own, peer) = all.sides(end)?;
    if g_unix_verbose.load(Relaxed) != 0 {
        log!("[usock] close(ep {number})");
    }
    own.is_closed = true;
    peer.readers.wake();
    own.writers.wake();
    peer.writers.wake();
    let ended = if peer.is_closed { all.connections[end.connection].take() } else { None };
    drop(all);
    drop(ended);
    Some(())
}

pub fn can_read(number: c_int) -> bool {
    with(number, false, |own, peer| !own.incoming.is_empty() || peer.writes_no_more())
}

pub fn can_write(number: c_int) -> bool {
    with(number, true, |own, peer| peer.incoming.room() > 0 || peer.is_closed || own.has_stopped_writing)
}

pub fn unread(number: c_int) -> Option<usize> {
    with(number, None, |own, _| Some(own.incoming.len()))
}

pub fn room_to_write(number: c_int) -> Option<usize> {
    with(number, None, |_, peer| Some(peer.incoming.room()))
}

pub fn program_of_peer(number: c_int) -> Option<c_int> {
    with(number, None, |_, peer| Some(peer.program))
}

pub fn pair() -> Option<[c_int; 2]> {
    let program = this_program();
    let connection = ALL.lock().connect([program; 2])?;
    Some([0, 1].map(|side| End { connection, side }.number()))
}

fn wait_for_any(numbers: &[c_int]) -> Option<usize> {
    let ends = || numbers.iter().map(|&number| End::from_number(number));
    wait_once(&ALL, |all, may_wait| {
        let ready = ends().position(|end| end.is_some_and(|end| all.can_read(end)));
        for end in ends().flatten() {
            if let Some((own, _)) = all.sides(end) {
                own.readers.leave();
                if ready.is_none() {
                    own.readers.join_if(may_wait);
                }
            }
        }
        ready
    })
}

pub fn print(out: &mut impl Write) -> fmt::Result {
    let all = ALL.lock();
    writeln!(out, "LISTENERS")?;
    for listener in all.listeners.iter().flatten() {
        writeln!(out, "  {}  backlog={}", listener.path, listener.pending.len())?;
    }
    if all.listeners.iter().all(Option::is_none) {
        writeln!(out, "  (none)")?;
    }
    writeln!(out, "CONNECTIONS")?;
    for (index, connection) in all.connections.iter().enumerate() {
        let Some([first, second]) = connection else { continue };
        write!(out, "  conn{index}: a2b={}B b2a={}B", second.incoming.len(), first.incoming.len())?;
        write!(out, "{}", if first.is_closed { " A-closed" } else { "" })?;
        writeln!(out, "{}", if second.is_closed { " B-closed" } else { "" })?;
    }
    if all.connections.iter().all(Option::is_none) {
        writeln!(out, "  (none)")?;
    }
    Ok(())
}

fn status(result: Option<()>) -> c_int {
    if result.is_some() { 0 } else { -1 }
}

fn index(number: c_int) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

pub fn has_pending(listener: usize) -> bool {
    let all = ALL.lock();
    all.listeners.get(listener).and_then(Option::as_ref).is_some_and(|listener| !listener.pending.is_empty())
}

pub fn accept_pending(listener: usize) -> Option<c_int> {
    has_pending(listener).then(|| accept(listener).map(End::number))?
}

pub fn stop(number: c_int, how: c_int) -> c_int {
    if how == STOP_WRITING || how == STOP_BOTH { status(stop_writing(number)) } else { 0 }
}

fn len(outcome: Outcome) -> c_long {
    outcome.map_or(-1, |len| len as c_long)
}

export! {
    fn unix_unlisten(listener: c_int) -> c_int { status(stop_listening(index(listener))) }
    fn unix_accept(listener: c_int) -> c_int { accept(index(listener)).map_or(-1, End::number) }
    fn unix_accept_nb(listener: c_int) -> c_int { accept_pending(index(listener)).unwrap_or(-1) }
    fn unix_pending(listener: c_int) -> c_int { has_pending(index(listener)).into() }
    fn unix_close(end: c_int) -> c_int { status(close(end)) }
    fn unix_shutdown(end: c_int, how: c_int) -> c_int { stop(end, how) }
    fn unix_readable(end: c_int) -> c_int { can_read(end).into() }
    fn unix_peer_pid(end: c_int) -> c_int { program_of_peer(end).unwrap_or(-1) }
}

export! {
    unsafe fn unix_listen(path: *const c_char) -> c_int { listen(bytes(path)).map_or(-1, |index| index as c_int) }
    unsafe fn unix_connect(path: *const c_char) -> c_int { connect(bytes(path)).unwrap_or(-1) }
    unsafe fn unix_send(end: c_int, bytes: *const c_void, len_: c_ulong) -> c_long {
        let bytes = slice(bytes.cast(), len_ as usize);
        len(descriptors::wait_until_done(|| send(end, bytes, Wait::Join)))
    }
    unsafe fn unix_send_ex(end: c_int, bytes: *const c_void, len_: c_ulong, does_not_wait: c_int) -> c_long {
        const TRY_AGAIN: c_long = -11;
        let bytes = slice(bytes.cast(), len_ as usize);
        if does_not_wait == 0 {
            return len(descriptors::wait_until_done(|| send(end, bytes, Wait::Join)));
        }
        match send(end, bytes, Wait::GiveUp) {
            Step::Done(outcome) => len(outcome),
            _ => TRY_AGAIN,
        }
    }
    unsafe fn unix_recv(end: c_int, out: *mut c_void, most: c_ulong) -> c_long {
        let out = slice_mut(out.cast(), most as usize);
        len(descriptors::wait_until_done(|| receive(end, out, Wait::Join)))
    }
    unsafe fn unix_wait_any(ends: *const c_int, count: c_int) -> c_int {
        match usize::try_from(count) {
            Ok(count @ 1..=MOST_WATCHED) => {
                wait_for_any(core::slice::from_raw_parts(ends, count)).map_or(-1, |index| index as c_int)
            }
            _ => -1,
        }
    }
    unsafe fn unix_socketpair(first: *mut c_int, second: *mut c_int) -> c_int {
        let Some([own, peer]) = pair() else { return -1 };
        first.write(own);
        second.write(peer);
        0
    }
}
