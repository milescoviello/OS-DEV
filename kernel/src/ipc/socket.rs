use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

use alloc::collections::VecDeque;
use capi::export;
use capi::memory::slice;

use super::ring::Ring;
use super::{Name, bytes};
use crate::bindings::{app_current_pid, app_note_unix_peer_ready, app_scm_drop_conn};
use crate::lock::Lock;
use crate::log;
use crate::task::{self, Task};
use crate::text::print_to;
use crate::wait::{Waiters, wait, wait_once};

const LISTENERS: usize = 32;
const CONNECTIONS: usize = 128;
const ROOM: usize = 65535;
const READERS_KNOWN: usize = 4;
const MOST_WATCHED: usize = 16;
const TRY_AGAIN: c_long = -11;
const STOP_WRITING: c_int = 1;
const STOP_BOTH: c_int = 2;

type Path = Name<127>;

#[unsafe(no_mangle)]
static g_unix_verbose: AtomicI32 = AtomicI32::new(0);

/// Kept for the report of a window that stopped: it says which threads read this side.
struct Readers {
    known: [c_int; READERS_KNOWN],
    count: usize,
    last: c_int,
    reads: u64,
}

impl Readers {
    fn note(&mut self, task: c_int) {
        self.last = task;
        self.reads += 1;
        if !self.known[..self.count].contains(&task) && self.count < READERS_KNOWN {
            self.known[self.count] = task;
            self.count += 1;
        }
    }
}

struct Side {
    incoming: Ring<ROOM>,
    program: c_int,
    owners: u32,
    is_closed: bool,
    has_stopped_writing: bool,
    readers: Waiters,
    writers: Waiters,
    known_readers: Readers,
}

impl Side {
    fn new(program: c_int) -> Self {
        Self {
            incoming: Ring::new(),
            program,
            owners: 1,
            is_closed: false,
            has_stopped_writing: false,
            readers: Waiters::new(),
            writers: Waiters::new(),
            known_readers: Readers { known: [0; READERS_KNOWN], count: 0, last: 0, reads: 0 },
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

fn listen(path: &[u8]) -> Option<usize> {
    let path = Path::whole(path)?;
    let mut all = ALL.lock();
    if let Some(known) = all.listeners.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.path == path)) {
        return Some(known);
    }
    let slot = all.listeners.iter().position(Option::is_none)?;
    all.listeners[slot] = Some(Listener { path, pending: VecDeque::new(), waiting: Waiters::new() });
    Some(slot)
}

fn stop_listening(index: usize) -> Option<()> {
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

fn connect(path: &[u8]) -> Option<End> {
    let path = Path::whole(path)?;
    let program = this_program();
    let mut all = ALL.lock();
    let listener = all.listeners.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.path == path))?;
    all.listeners[listener].as_mut()?.pending.try_reserve(1).ok()?;
    let connection = all.connect([program, 0])?;
    let listener = all.listeners[listener].as_mut()?;
    listener.pending.push_back(connection);
    listener.waiting.wake();
    Some(End { connection, side: 0 })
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

fn send(number: c_int, bytes: &[u8], waits: bool) -> c_long {
    if bytes.is_empty() {
        return 0;
    }
    let Some(end) = End::from_number(number) else { return -1 };
    let sent = wait(&ALL, |all| {
        let Some((own, peer)) = all.sides(end) else { return Some(-1) };
        own.writers.leave();
        if peer.is_closed || own.has_stopped_writing {
            return Some(-1);
        }
        let len = peer.incoming.put(bytes);
        if len > 0 {
            peer.readers.wake();
            return Some(len as c_long);
        }
        if !waits {
            return Some(TRY_AGAIN);
        }
        own.writers.join();
        None
    });
    if sent > 0 {
        // SAFETY: takes a plain number, and no lock is held.
        unsafe { app_note_unix_peer_ready(number ^ 1) };
    }
    sent
}

/// # Safety
/// `out` has room for `most` bytes.
unsafe fn receive(number: c_int, out: *mut u8, most: usize) -> c_long {
    let Some(end) = End::from_number(number) else { return -1 };
    wait(&ALL, |all| {
        let Some((own, peer)) = all.sides(end) else { return Some(-1) };
        own.readers.leave();
        if own.is_closed {
            return Some(-1);
        }
        if own.incoming.is_empty() {
            if peer.writes_no_more() {
                if g_unix_verbose.load(Relaxed) != 0 {
                    log!(
                        "[usock] recv(ep {number}) EOF: closed={} stopped={}",
                        peer.is_closed,
                        peer.has_stopped_writing
                    );
                }
                return Some(0);
            }
            own.readers.join();
            return None;
        }
        own.known_readers.note(task::id());
        // SAFETY: passed on to the caller.
        let len = unsafe { own.incoming.take(out, most) };
        if len > 0 {
            peer.writers.wake();
        }
        Some(len as c_long)
    })
}

fn stop_writing(own: &mut Side, peer: &mut Side) {
    own.has_stopped_writing = true;
    peer.readers.wake();
    own.writers.wake();
    peer.writers.wake();
}

fn close(number: c_int) -> Option<()> {
    let end = End::from_number(number)?;
    let mut all = ALL.lock();
    let (own, peer) = all.sides(end)?;
    if g_unix_verbose.load(Relaxed) != 0 {
        log!("[usock] close(ep {number}) refs={}", own.owners);
    }
    own.owners = own.owners.saturating_sub(1);
    if own.owners > 0 {
        return Some(());
    }
    own.is_closed = true;
    peer.readers.wake();
    own.writers.wake();
    peer.writers.wake();
    if peer.is_closed {
        all.connections[end.connection] = None;
        drop(all);
        // SAFETY: takes a plain number, and no lock is held.
        unsafe { app_scm_drop_conn(end.connection as c_int) };
    }
    Some(())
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

fn print(out: &mut impl Write) -> fmt::Result {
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

fn has_pending(number: c_int) -> bool {
    let all = ALL.lock();
    all.listeners.get(index(number)).and_then(Option::as_ref).is_some_and(|listener| !listener.pending.is_empty())
}

fn accept_number(number: c_int) -> c_int {
    accept(index(number)).map_or(-1, End::number)
}

export! {
    fn unix_unlisten(listener: c_int) -> c_int { status(stop_listening(index(listener))) }
    fn unix_accept(listener: c_int) -> c_int { accept_number(listener) }
    fn unix_accept_nb(listener: c_int) -> c_int { if has_pending(listener) { accept_number(listener) } else { -1 } }
    fn unix_pending(listener: c_int) -> c_int { has_pending(listener).into() }
    fn unix_ref(end: c_int) -> c_int {
        with(end, -1, |own, _| {
            own.owners += 1;
            0
        })
    }
    fn unix_close(end: c_int) -> c_int { status(close(end)) }
    fn unix_shutdown(end: c_int, how: c_int) -> c_int {
        if how != STOP_WRITING && how != STOP_BOTH {
            return 0;
        }
        with(end, -1, |own, peer| {
            stop_writing(own, peer);
            0
        })
    }
    fn unix_readable(end: c_int) -> c_int { with(end, false, |own, peer| !own.incoming.is_empty() || peer.writes_no_more()).into() }
    fn unix_writable(end: c_int) -> c_int {
        with(end, true, |own, peer| peer.incoming.room() > 0 || peer.is_closed || own.has_stopped_writing).into()
    }
    fn unix_nread(end: c_int) -> c_long { with(end, -1, |own, _| own.incoming.len() as c_long) }
    fn unix_txqueued(end: c_int) -> c_long { with(end, -1, |_, peer| peer.incoming.len() as c_long) }
    fn unix_txroom(end: c_int) -> c_int { with(end, -1, |_, peer| peer.incoming.room() as c_int) }
    fn unix_peer_reader_waiting(end: c_int) -> c_int { with(end, -1, |_, peer| peer.readers.has_any().into()) }
    fn unix_peer_pid(end: c_int) -> c_int { with(end, -1, |_, peer| peer.program) }
    fn unix_ep_conn(end: c_int) -> c_int { with(end, -1, |_, _| end >> 1) }
    fn unix_ring_bytes() -> c_int { ROOM as c_int }
}

export! {
    unsafe fn unix_listen(path: *const c_char) -> c_int { listen(bytes(path)).map_or(-1, |index| index as c_int) }
    unsafe fn unix_connect(path: *const c_char) -> c_int { connect(bytes(path)).map_or(-1, End::number) }
    unsafe fn unix_send(end: c_int, bytes: *const c_void, len: c_ulong) -> c_long {
        send(end, slice(bytes.cast(), len as usize), true)
    }
    unsafe fn unix_send_ex(end: c_int, bytes: *const c_void, len: c_ulong, does_not_wait: c_int) -> c_long {
        send(end, slice(bytes.cast(), len as usize), does_not_wait == 0)
    }
    unsafe fn unix_recv(end: c_int, out: *mut c_void, most: c_ulong) -> c_long {
        receive(end, out.cast(), most as usize)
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
        let program = this_program();
        let Some(connection) = ALL.lock().connect([program; 2]) else { return -1 };
        first.write(End { connection, side: 0 }.number());
        second.write(End { connection, side: 1 }.number());
        0
    }
    unsafe fn unix_peer_readers(end: c_int, count: *mut c_int, last: *mut c_int, reads: *mut c_ulong) {
        let readers = with(end, None, |_, peer| {
            let Readers { count, last, reads, .. } = peer.known_readers;
            Some((count as c_int, last, reads))
        });
        match readers {
            Some(known) => {
                count.write(known.0);
                last.write(known.1);
                reads.write(known.2);
            }
            None => count.write(-1),
        }
    }
    unsafe fn unix_format(out: *mut c_char, room: c_int) -> c_int { print_to(out, room, |out| print(out)) }
}
