use core::ffi::c_int;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use alloc::collections::VecDeque;
use alloc::sync::Arc;

use super::ring::Ring;
use super::{Name, mailbox};
use crate::descriptors::{self, FAILED, HAS_FAILED, HUNG_UP, Open, PEER_WRITES_NO_MORE, Refusal, Step};
use crate::lock::Lock;
use crate::log;
use crate::processes::Process;
use crate::task::Task;
use crate::wait::{Wait, Waiters, wait_until_signal};

const LISTENERS: usize = 256;
const CONNECTIONS: usize = 1024;
/// Programs count on what Linux gives: they write this much before the other side reads.
pub const ROOM: usize = 212_992;
const MOST_FILES: usize = 1024;
const STOP_READING: c_int = 0;
const STOP_WRITING: c_int = 1;
const STOP_BOTH: c_int = 2;

type Path = Name<127>;

pub static LOGS_SOCKETS: AtomicBool = AtomicBool::new(false);

/// Linux hands over a file together with the bytes of its message, and some programs count on it.
struct Passed {
    start: u64,
    end: Option<u64>,
    file: Arc<Open>,
}

struct Side {
    incoming: Ring<ROOM>,
    came: u64,
    files: VecDeque<Passed>,
    program: c_int,
    name: Option<mailbox::Name>,
    is_closed: bool,
    has_stopped_writing: bool,
    has_stopped_reading: bool,
    was_reset: bool,
    readers: Waiters,
    writers: Waiters,
}

impl Side {
    fn new(program: c_int) -> Self {
        Self {
            incoming: Ring::new(),
            came: 0,
            files: VecDeque::new(),
            program,
            name: None,
            is_closed: false,
            has_stopped_writing: false,
            has_stopped_reading: false,
            was_reset: false,
            readers: Waiters::new(),
            writers: Waiters::new(),
        }
    }

    fn writes_no_more(&self) -> bool {
        self.is_closed || self.has_stopped_writing
    }

    fn reads_no_more(&self) -> bool {
        self.is_closed || self.has_stopped_reading
    }

    fn hears_no_more(&self, peer: &Self) -> bool {
        self.has_stopped_reading || peer.writes_no_more()
    }

    fn taken(&self) -> u64 {
        self.came - self.incoming.len() as u64
    }

    fn put(&mut self, bytes: &[u8]) -> usize {
        let len = self.incoming.put(bytes);
        self.came += len as u64;
        if len > 0 {
            let waiting = self.files.iter_mut().rev().take_while(|passed| passed.end.is_none());
            waiting.for_each(|passed| passed.end = Some(self.came));
        }
        len
    }

    fn take(&mut self, out: &mut [u8]) -> usize {
        let (taken, len) = (self.taken(), out.len().min(self.incoming.len()));
        let next = self.files.iter().find_map(|passed| Some((passed.start, passed.end.filter(|&end| end > taken)?)));
        let len = match next {
            Some((start, end)) if start < taken + len as u64 => len.min((end - taken) as usize),
            _ => len,
        };
        self.incoming.take(&mut out[..len])
    }

    fn has_read_file(&self) -> bool {
        self.files.front().is_some_and(|passed| passed.start < self.taken())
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
        self.sides(end).is_some_and(|(own, peer)| !own.incoming.is_empty() || own.hears_no_more(peer))
    }
}

fn this_program() -> c_int {
    Process::current().map_or(-1, Process::id)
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

pub fn is_listened_on(path: &[u8]) -> bool {
    ALL.lock().listeners.iter().flatten().any(|listener| listener.path.as_bytes() == path)
}

pub fn stop_listening(index: usize) -> Option<()> {
    let mut all = ALL.lock();
    let mut listener = all.listeners.get_mut(index)?.take()?;
    for connection in listener.pending {
        if let Some((accepted, asked)) = all.sides(End { connection, side: 1 }) {
            accepted.is_closed = true;
            asked.was_reset = true;
            asked.readers.wake();
        }
    }
    listener.waiting.wake();
    Some(())
}

pub fn connect(path: &[u8], own_name: Option<mailbox::Name>) -> Option<c_int> {
    let path = Path::whole(path)?;
    let program = this_program();
    let mut all = ALL.lock();
    let listener = all.listeners.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.path == path))?;
    all.listeners[listener].as_mut()?.pending.try_reserve(1).ok()?;
    let connection = all.connect([program, 0])?;
    let end = End { connection, side: 0 };
    all.sides(end)?.0.name = own_name;
    let listener = all.listeners[listener].as_mut()?;
    listener.pending.push_back(connection);
    listener.waiting.wake();
    Some(end.number())
}

pub fn set_name(number: c_int, name: mailbox::Name) {
    with(number, (), |own, _| own.name = Some(name));
}

pub fn name_of_peer(number: c_int) -> Option<mailbox::Name> {
    with(number, None, |_, peer| peer.name.clone())
}

fn accept(index: usize) -> Option<End> {
    let program = this_program();
    wait_until_signal(&ALL, |all, may_wait| {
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
        if peer.reads_no_more() || own.has_stopped_writing {
            return Step::Done(Err(Refusal::PeerIsGone));
        }
        let len = peer.put(bytes);
        if len > 0 {
            peer.readers.wake();
            return Step::Done(Ok(len));
        }
        own.writers.join_if(wait);
        Step::Blocked { moved: 0 }
    });
    if let Step::Done(Ok(1..)) = step {
        descriptors::signal_local_change(number ^ 1);
    }
    step
}

pub fn hear(number: c_int, writes: bool, joins: bool) {
    with(number, (), |own, _| {
        own.readers.hear(joins);
        own.writers.hear(joins && writes);
    });
}

pub fn hear_of_callers(index: usize, joins: bool) {
    if let Some(listener) = ALL.lock().listeners.get_mut(index).and_then(Option::as_mut) {
        listener.waiting.hear(joins);
    }
}

pub fn times_changed(number: c_int) -> u32 {
    with(number, 0, |own, _| own.readers.times_woken().wrapping_add(own.writers.times_woken()))
}

pub fn receive(number: c_int, out: &mut [u8], wait: Wait) -> Step {
    take(number, out, wait, false)
}

pub fn look(number: c_int, out: &mut [u8], wait: Wait) -> Step {
    take(number, out, wait, true)
}

fn take(number: c_int, out: &mut [u8], wait: Wait, stays: bool) -> Step {
    with(number, FAILED, |own, peer| {
        own.readers.leave();
        if own.is_closed {
            return FAILED;
        }
        if !own.incoming.is_empty() {
            if stays {
                return Step::Done(Ok(own.incoming.look(out)));
            }
            let len = own.take(out);
            if len > 0 {
                peer.writers.wake();
            }
            return Step::Done(Ok(len));
        }
        if core::mem::take(&mut own.was_reset) {
            return Step::Done(Err(Refusal::IsReset));
        }
        if own.hears_no_more(peer) {
            if LOGS_SOCKETS.load(Relaxed) {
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
    peer.files.push_back(Passed { start: peer.came, end: None, file });
    Some(())
}

pub fn receive_file(number: c_int) -> Option<Arc<Open>> {
    with(number, None, |own, _| own.files.pop_front()).map(|passed| passed.file)
}

pub fn receive_read_file(number: c_int) -> Option<Arc<Open>> {
    let passed = with(number, None, |own, peer| {
        peer.writers.wake();
        if own.has_read_file() { own.files.pop_front() } else { None }
    });
    passed.map(|passed| passed.file)
}

pub fn put_file_back(number: c_int, file: Arc<Open>) {
    with(number, (), |own, _| own.files.push_front(Passed { start: 0, end: Some(0), file }));
}

pub fn has_read_file(number: c_int) -> bool {
    with(number, false, |own, _| own.has_read_file())
}

/// The files of a message go before its bytes, so both must fit before the first of them goes. Only the reader of this
/// connection wakes the writer: when other connections hold all the places, waiting could take forever.
pub fn wait_for_room(number: c_int, len: usize, files: usize, wait: Wait) -> Step {
    let mut all = ALL.lock();
    let has_places = all.room_for_files() >= files;
    let Some((own, peer)) = End::from_number(number).and_then(|end| all.sides(end)) else { return FAILED };
    own.writers.leave();
    let is_over = peer.reads_no_more() || own.has_stopped_writing;
    if is_over || has_places && peer.incoming.room() >= len.min(ROOM) {
        return Step::Done(Ok(0));
    }
    if !has_places && peer.files.is_empty() {
        return Step::Done(Err(Refusal::TryAgain));
    }
    own.writers.join_if(wait);
    Step::Blocked { moved: 0 }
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
    if LOGS_SOCKETS.load(Relaxed) {
        log!("[usock] close(ep {number})");
    }
    own.is_closed = true;
    peer.was_reset |= !own.incoming.is_empty();
    peer.readers.wake();
    own.readers.wake();
    own.writers.wake();
    peer.writers.wake();
    let ended = if peer.is_closed { all.connections[end.connection].take() } else { None };
    drop(all);
    drop(ended);
    Some(())
}

pub fn can_read(number: c_int) -> bool {
    with(number, false, |own, peer| !own.incoming.is_empty() || own.hears_no_more(peer))
}

pub fn can_write(number: c_int) -> bool {
    with(number, true, |own, peer| peer.incoming.room() > 0 || peer.reads_no_more() || own.has_stopped_writing)
}

pub fn ended(number: c_int) -> u32 {
    with(number, HUNG_UP, |own, peer| {
        let is_deaf = own.hears_no_more(peer);
        let is_mute = own.has_stopped_writing || peer.reads_no_more();
        let hung_up = if peer.is_closed || is_deaf && is_mute { HUNG_UP } else { 0 };
        let failed = if own.was_reset { HAS_FAILED } else { 0 };
        hung_up | failed | if is_deaf { PEER_WRITES_NO_MORE } else { 0 }
    })
}

pub fn take_reset(number: c_int) -> bool {
    with(number, false, |own, _| core::mem::take(&mut own.was_reset))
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

pub fn wait_for_any(numbers: &[c_int]) -> Option<usize> {
    let ends = || numbers.iter().map(|&number| End::from_number(number));
    wait_until_signal(&ALL, |all, may_wait| {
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

pub fn times_asked(listener: usize) -> u32 {
    let all = ALL.lock();
    all.listeners.get(listener).and_then(Option::as_ref).map_or(0, |listener| listener.waiting.times_woken())
}

pub fn has_pending(listener: usize) -> bool {
    let all = ALL.lock();
    all.listeners.get(listener).and_then(Option::as_ref).is_some_and(|listener| !listener.pending.is_empty())
}

pub fn accept_pending(listener: usize) -> Option<c_int> {
    has_pending(listener).then(|| accept(listener).map(End::number))?
}

pub fn stop(number: c_int, how: c_int) -> c_int {
    if how == STOP_READING || how == STOP_BOTH {
        with(number, (), |own, peer| {
            own.has_stopped_reading = true;
            own.readers.wake();
            own.writers.wake();
            peer.writers.wake();
        });
    }
    if how == STOP_WRITING || how == STOP_BOTH { status(stop_writing(number)) } else { 0 }
}

pub fn unix_unlisten(listener: c_int) -> c_int {
    status(stop_listening(index(listener)))
}

pub fn unix_accept(listener: c_int) -> c_int {
    accept(index(listener)).map_or(-1, End::number)
}

pub fn unix_shutdown(end: c_int, how: c_int) -> c_int {
    stop(end, how)
}
