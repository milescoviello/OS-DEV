use core::ffi::{c_char, c_int, c_long, c_uint, c_void};
use core::fmt::{self, Write};

use alloc::vec::Vec;
use capi::export;
use capi::memory::slice;

use super::{Name, shared_memory};
use crate::bindings::{app_shm_open, sembuf};
use crate::lock::Lock;
use crate::task::Task;
use crate::text::print_to;
use crate::wait::{Waiters, wait};

const PRIVATE: c_int = 0;
const CREATE: c_int = 0x200;
const DO_NOT_WAIT: c_int = 0x800;
const REMOVE: c_int = 0;
const GET_VALUE: c_int = 12;
const SET_VALUE: c_int = 16;

const SETS: usize = 16;
const SEMAPHORES_EACH: usize = 16;
const QUEUES: usize = 8;
const MESSAGES_EACH: usize = 32;
const LONGEST_MESSAGE: usize = 192;
const SEGMENTS: usize = 16;

struct Keyed<T> {
    key: c_int,
    content: T,
}

type Table<T, const SIZE: usize> = Lock<[Option<Keyed<T>>; SIZE]>;

struct Set {
    values: [c_int; SEMAPHORES_EACH],
    count: usize,
    waiting: Waiters,
}

struct Message {
    kind: c_long,
    bytes: Vec<u8>,
}

struct Queue {
    /// In the order they were sent.
    messages: Vec<Message>,
    senders: Waiters,
    receivers: Waiters,
}

struct Segment {
    size: u64,
}

static ALL_SETS: Table<Set, SETS> = Lock::new([const { None }; SETS]);
static ALL_QUEUES: Table<Queue, QUEUES> = Lock::new([const { None }; QUEUES]);
static ALL_SEGMENTS: Table<Segment, SEGMENTS> = Lock::new([const { None }; SEGMENTS]);

fn find_or_make<T, const SIZE: usize>(table: &Table<T, SIZE>, key: c_int, flags: c_int, content: T) -> c_int {
    let mut table = table.lock();
    if key != PRIVATE {
        if let Some(known) = table.iter().position(|slot| slot.as_ref().is_some_and(|slot| slot.key == key)) {
            return known as c_int;
        }
        if flags & CREATE == 0 {
            return -1;
        }
    }
    let Some(slot) = table.iter().position(Option::is_none) else { return -1 };
    table[slot] = Some(Keyed { key, content });
    slot as c_int
}

fn slot<T, const SIZE: usize>(table: &mut [Option<Keyed<T>>; SIZE], id: c_int) -> Option<&mut Option<Keyed<T>>> {
    table.get_mut(usize::try_from(id).ok()?).filter(|slot| slot.is_some())
}

fn content<T, const SIZE: usize>(table: &mut [Option<Keyed<T>>; SIZE], id: c_int) -> Option<&mut T> {
    slot(table, id)?.as_mut().map(|keyed| &mut keyed.content)
}

pub fn forget(task: *mut Task) {
    ALL_SETS.lock().iter_mut().flatten().for_each(|set| set.content.waiting.forget(task));
    for queue in ALL_QUEUES.lock().iter_mut().flatten() {
        queue.content.senders.forget(task);
        queue.content.receivers.forget(task);
    }
}

/// All of the changes happen together, or none does.
fn change_set(id: c_int, changes: &[sembuf]) -> c_int {
    if changes.is_empty() || changes.len() > SEMAPHORES_EACH {
        return -1;
    }
    wait(&ALL_SETS, |sets| {
        let Some(set) = content(sets, id) else { return Some(-1) };
        set.waiting.leave();
        let place = |change: &sembuf| usize::try_from(change.sem_num).ok().filter(|&place| place < set.count);
        if changes.iter().any(|change| place(change).is_none()) {
            return Some(-1);
        }
        let must_wait = |change: &&sembuf| {
            let (value, by) = (place(change).map_or(0, |place| set.values[place]), c_int::from(change.sem_op));
            by < 0 && value + by < 0 || by == 0 && value != 0
        };
        let mut blocking = changes.iter().filter(must_wait).peekable();
        if blocking.peek().is_none() {
            for change in changes {
                set.values[change.sem_num as usize] += c_int::from(change.sem_op);
            }
            set.waiting.wake();
            return Some(0);
        }
        if blocking.any(|change| c_int::from(change.sem_flg) & DO_NOT_WAIT != 0) || set.waiting.is_full() {
            return Some(-1);
        }
        set.waiting.join();
        None
    })
}

fn control_set(id: c_int, semaphore: c_int, command: c_int, value: c_int) -> Option<c_int> {
    let mut sets = ALL_SETS.lock();
    let slot = slot(&mut sets, id)?;
    let set = &mut slot.as_mut()?.content;
    if command == REMOVE {
        set.waiting.wake();
        *slot = None;
        return Some(0);
    }
    let place = usize::try_from(semaphore).ok().filter(|&place| place < set.count)?;
    match command {
        GET_VALUE => Some(set.values[place]),
        SET_VALUE => {
            set.values[place] = value;
            set.waiting.wake();
            Some(0)
        }
        _ => None,
    }
}

fn send(id: c_int, kind: c_long, bytes: &[u8], flags: c_int) -> c_int {
    if kind <= 0 || bytes.len() > LONGEST_MESSAGE {
        return -1;
    }
    wait(&ALL_QUEUES, |queues| {
        let Some(queue) = content(queues, id) else { return Some(-1) };
        queue.senders.leave();
        if queue.messages.len() < MESSAGES_EACH {
            let mut copy = Vec::new();
            if copy.try_reserve_exact(bytes.len()).is_err() || queue.messages.try_reserve(1).is_err() {
                return Some(-1);
            }
            copy.extend_from_slice(bytes);
            queue.messages.push(Message { kind, bytes: copy });
            queue.receivers.wake();
            return Some(0);
        }
        if flags & DO_NOT_WAIT != 0 || queue.senders.is_full() {
            return Some(-1);
        }
        queue.senders.join();
        None
    })
}

/// 0 takes the oldest message, a positive number the oldest of that kind, and a negative one the lowest kind up to it.
fn choose(messages: &[Message], wanted: c_long) -> Option<usize> {
    if wanted >= 0 {
        return messages.iter().position(|message| wanted == 0 || message.kind == wanted);
    }
    let kinds = messages.iter().map(|message| message.kind).enumerate();
    kinds.filter(|(_, kind)| *kind <= wanted.wrapping_neg()).min_by_key(|(_, kind)| *kind).map(|(at, _)| at)
}

fn receive(id: c_int, wanted: c_long, flags: c_int) -> Option<Message> {
    wait(&ALL_QUEUES, |queues| {
        let Some(queue) = content(queues, id) else { return Some(None) };
        queue.receivers.leave();
        if let Some(chosen) = choose(&queue.messages, wanted) {
            let message = queue.messages.remove(chosen);
            queue.senders.wake();
            return Some(Some(message));
        }
        if flags & DO_NOT_WAIT != 0 || queue.receivers.is_full() {
            return Some(None);
        }
        queue.receivers.join();
        None
    })
}

fn segment_name(id: c_int) -> Name<15> {
    struct Tail(Name<15>);
    impl Write for Tail {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            let end = self.0.len + text.len();
            self.0.bytes.get_mut(self.0.len..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
            self.0.len = end;
            Ok(())
        }
    }
    let mut name = Tail(Name::EMPTY);
    let _ = write!(name, "sysvshm{id:02}");
    name.0
}

fn attach(id: c_int) -> u64 {
    let Some(size) = content(&mut ALL_SEGMENTS.lock(), id).map(|segment| segment.size) else { return 0 };
    let mut name = [0; 16];
    let text = segment_name(id);
    name[..text.len].copy_from_slice(text.as_bytes());
    // SAFETY: the name ends in a zero, and no lock is held.
    unsafe { app_shm_open(name.as_ptr().cast(), size) }
}

fn remove_segment(id: c_int) -> Option<()> {
    *slot(&mut ALL_SEGMENTS.lock(), id)? = None;
    shared_memory::unlink(segment_name(id).as_bytes());
    Some(())
}

export! {
    fn sysv_semget(key: c_int, count: c_int, flags: c_int) -> c_int {
        match usize::try_from(count) {
            Ok(count @ 1..=SEMAPHORES_EACH) => {
                let set = Set { values: [0; SEMAPHORES_EACH], count, waiting: Waiters::new() };
                find_or_make(&ALL_SETS, key, flags, set)
            }
            _ => -1,
        }
    }
    fn sysv_semctl(id: c_int, semaphore: c_int, command: c_int, value: c_int) -> c_int {
        control_set(id, semaphore, command, value).unwrap_or(-1)
    }
    fn sysv_msgget(key: c_int, flags: c_int) -> c_int {
        let queue = Queue { messages: Vec::new(), senders: Waiters::new(), receivers: Waiters::new() };
        find_or_make(&ALL_QUEUES, key, flags, queue)
    }
    fn sysv_msgctl(id: c_int, command: c_int) -> c_int {
        let mut queues = ALL_QUEUES.lock();
        let Some(slot) = slot(&mut queues, id).filter(|_| command == REMOVE) else { return -1 };
        if let Some(mut queue) = slot.take() {
            queue.content.senders.wake();
            queue.content.receivers.wake();
        }
        0
    }
    fn sysv_shmget(key: c_int, size: u64, flags: c_int) -> c_int {
        if size == 0 || size > shared_memory::MOST_BYTES {
            return -1;
        }
        find_or_make(&ALL_SEGMENTS, key, flags, Segment { size })
    }
    fn sysv_shmat(id: c_int) -> u64 { attach(id) }
    fn sysv_shmctl(id: c_int, command: c_int) -> c_int {
        if command == REMOVE && remove_segment(id).is_some() { 0 } else { -1 }
    }
}

fn print_each<T, const SIZE: usize>(
    table: &Table<T, SIZE>,
    out: &mut impl Write,
    print: impl Fn(&T, &mut dyn Write) -> fmt::Result,
) -> fmt::Result {
    for (id, slot) in table.lock().iter().enumerate() {
        if let Some(Keyed { key, content }) = slot {
            write!(out, "{id} {key} ")?;
            print(content, out)?;
            writeln!(out)?;
        }
    }
    Ok(())
}

export! {
    unsafe fn sysv_semop(id: c_int, changes: *mut sembuf, count: c_uint) -> c_int {
        if count as usize > SEMAPHORES_EACH {
            return -1;
        }
        change_set(id, core::slice::from_raw_parts(changes, count as usize))
    }
    unsafe fn sysv_msgsnd(id: c_int, kind: c_long, data: *const c_void, len: c_int, flags: c_int) -> c_int {
        let Ok(len) = usize::try_from(len) else { return -1 };
        send(id, kind, slice(data.cast(), len), flags)
    }
    unsafe fn sysv_msgrcv(
        id: c_int, wanted: c_long, out: *mut c_void, room: c_int, kind: *mut c_long, flags: c_int,
    ) -> c_int {
        let Some(message) = receive(id, wanted, flags) else { return -1 };
        let len = message.bytes.len().min(usize::try_from(room).unwrap_or(0));
        out.cast::<u8>().copy_from_nonoverlapping(message.bytes.as_ptr(), len);
        if let Some(kind) = kind.as_mut() {
            *kind = message.kind;
        }
        len as c_int
    }
    unsafe fn sysv_sem_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| {
            print_each(&ALL_SETS, out, |set, out| {
                set.values[..set.count].iter().enumerate().try_for_each(|(at, value)| {
                    write!(out, "{}{value}", if at == 0 { "" } else { "," })
                })
            })
        })
    }
    unsafe fn sysv_msg_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| print_each(&ALL_QUEUES, out, |queue, out| write!(out, "{}", queue.messages.len())))
    }
    unsafe fn sysv_shm_format(out: *mut c_char, room: c_int) -> c_int {
        print_to(out, room, |out| print_each(&ALL_SEGMENTS, out, |segment, out| write!(out, "{}", segment.size)))
    }
}
