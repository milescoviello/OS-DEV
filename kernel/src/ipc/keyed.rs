use alloc::vec::Vec;
use core::ffi::{c_int, c_long};

use crate::lock::Lock;
use crate::memory_files::{File, Shared};
use crate::processes::Process;
use crate::processes::capabilities::Capability::ActAsOwner;
use crate::processes::identity::{self, Identity, READ, WRITE};
use crate::task::{self, Task};
use crate::timer::{self, clock_chip};
use crate::wait::{Wait, Waiters, is_interrupted, wait_until_signal};

pub const CREATES: c_int = 0o1000;
pub const ONLY_NEW: c_int = 0o2000;
pub const DOES_NOT_WAIT: c_int = 0o4000;

const PRIVATE: c_int = 0;
const PERMISSIONS: c_int = 0o777;
const MOST: usize = 128;
const HIGHEST_VALUE: c_int = 32767;
pub const LONGEST_MESSAGE: usize = 8192;
pub const MOST_SEMAPHORES: usize = 250;
pub const MOST_CHANGES: usize = 64;
const MOST_QUEUED_BYTES: usize = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Exists,
    NotThere,
    NotAllowed,
    Wrong,
    TooLarge,
    TooLong,
    NoRoom,
    NoMemory,
    TryAgain,
    Interrupted,
    Removed,
}

pub type Result<T> = core::result::Result<T, Refused>;

#[derive(Clone, Copy)]
pub struct Owner {
    pub key: c_int,
    pub creator: [u32; 2],
    pub ids: [u32; 2],
    pub mode: u32,
    pub changed_s: u32,
}

pub struct Keyed<T> {
    pub owner: Owner,
    turn: c_int,
    pub content: T,
}

pub struct Table<T>(Vec<Option<Keyed<T>>>);

fn now() -> u32 {
    clock_chip::seconds()
}

fn who() -> Identity {
    Process::current().map_or(Identity::ROOT, identity::of)
}

pub fn own_id() -> c_int {
    Process::current().map_or(0, Process::id)
}

impl<T> Table<T> {
    const fn new() -> Self {
        Self(Vec::new())
    }

    fn all(&mut self) -> impl Iterator<Item = &mut Keyed<T>> {
        self.0.iter_mut().flatten()
    }

    fn id_of_key(&self, key: c_int) -> Option<(c_int, &Keyed<T>)> {
        let mut known = self.0.iter().enumerate().filter_map(|(at, slot)| Some((at, slot.as_ref()?)));
        known.find(|(_, keyed)| keyed.owner.key == key).map(|(at, keyed)| (id_of(at, keyed.turn), keyed))
    }

    fn find_or_add(
        &mut self,
        key: c_int,
        flags: c_int,
        fits: impl FnOnce(&T) -> bool,
        make: impl FnOnce() -> Result<T>,
    ) -> Result<c_int> {
        let who = who();
        if key != PRIVATE
            && let Some((id, known)) = self.id_of_key(key)
        {
            let wanted = (flags & PERMISSIONS) as u32 >> 6 & (READ | WRITE);
            return match () {
                () if flags & (CREATES | ONLY_NEW) == CREATES | ONLY_NEW => Err(Refused::Exists),
                () if !who.may(known.owner.ids, known.owner.mode, wanted) => Err(Refused::NotAllowed),
                () if !fits(&known.content) => Err(Refused::Wrong),
                () => Ok(id),
            };
        }
        if key != PRIVATE && flags & CREATES == 0 {
            return Err(Refused::NotThere);
        }
        let at = self.0.iter().position(Option::is_none).unwrap_or(self.0.len());
        if at == MOST {
            return Err(Refused::NoRoom);
        }
        let content = make()?;
        if at == self.0.len() {
            self.0.try_reserve(1).map_err(|_| Refused::NoMemory)?;
            self.0.push(None);
        }
        let ids = [who.user.effective, who.group.effective];
        let mode = (flags & PERMISSIONS) as u32;
        let turn = next_turn();
        self.0[at] = Some(Keyed { owner: Owner { key, creator: ids, ids, mode, changed_s: now() }, turn, content });
        Ok(id_of(at, turn))
    }

    fn slot(&mut self, id: c_int) -> Result<&mut Option<Keyed<T>>> {
        let slot = self.0.get_mut(usize::try_from(id).map_err(|_| Refused::Wrong)? % MOST).ok_or(Refused::Wrong)?;
        let is_it = slot.as_ref().is_some_and(|keyed| keyed.turn == id / MOST as c_int);
        if is_it { Ok(slot) } else { Err(Refused::Wrong) }
    }

    pub fn get(&mut self, id: c_int, wanted: u32) -> Result<&mut Keyed<T>> {
        let keyed = self.slot(id)?.as_mut().ok_or(Refused::Wrong)?;
        if who().may(keyed.owner.ids, keyed.owner.mode, wanted) { Ok(keyed) } else { Err(Refused::NotAllowed) }
    }

    fn check_owner(&mut self, id: c_int) -> Result<()> {
        let owner = self.slot(id)?.as_ref().ok_or(Refused::Wrong)?.owner;
        let who = who();
        let is_owner = [owner.ids[0], owner.creator[0]].contains(&who.user.effective);
        if is_owner || who.can(ActAsOwner) { Ok(()) } else { Err(Refused::NotAllowed) }
    }

    pub fn change_owner(&mut self, id: c_int, ids: [u32; 2], mode: u32) -> Result<()> {
        self.check_owner(id)?;
        let owner = &mut self.slot(id)?.as_mut().ok_or(Refused::Wrong)?.owner;
        (owner.ids, owner.mode, owner.changed_s) = (ids, mode & PERMISSIONS as u32, now());
        Ok(())
    }

    fn remove(&mut self, id: c_int) -> Result<Keyed<T>> {
        self.check_owner(id)?;
        self.slot(id)?.take().ok_or(Refused::Wrong)
    }
}

fn next_turn() -> c_int {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static TURN: AtomicU32 = AtomicU32::new(0);
    const TURNS: u32 = i32::MAX as u32 / MOST as u32;
    (TURN.fetch_add(1, Relaxed) % TURNS) as c_int
}

fn id_of(at: usize, turn: c_int) -> c_int {
    turn * MOST as c_int + at as c_int
}

pub struct Segment {
    pub size: u64,
    file: Shared,
    pub creator: c_int,
    pub last: c_int,
    pub times_s: [u32; 2],
    is_removed: bool,
}

pub static SEGMENTS: Lock<Table<Segment>> = Lock::new(Table::new());

impl Segment {
    pub fn count_attached(&self) -> u32 {
        self.file.file().users() - 1
    }
}

fn forget_removed(segments: &mut Table<Segment>) {
    for slot in &mut segments.0 {
        if slot.as_ref().is_some_and(|keyed| keyed.content.is_removed && keyed.content.count_attached() == 0) {
            *slot = None;
        }
    }
}

pub fn segment(key: c_int, size: u64, flags: c_int) -> Result<c_int> {
    let make = || {
        if size == 0 {
            return Err(Refused::Wrong);
        }
        let file = Shared::from_owned(File::new(b"SYSV").ok_or(Refused::NoRoom)?);
        file.file().resize(size).ok_or(Refused::NoMemory)?;
        Ok(Segment { size, file, creator: own_id(), last: 0, times_s: [0; 2], is_removed: false })
    };
    let mut segments = SEGMENTS.lock();
    forget_removed(&mut segments);
    segments.find_or_add(key, flags, |known| size <= known.size, make)
}

pub fn file_to_attach(id: c_int, writes: bool) -> Result<(Shared, u64)> {
    let mut segments = SEGMENTS.lock();
    forget_removed(&mut segments);
    let segment = &mut segments.get(id, if writes { READ | WRITE } else { READ })?.content;
    (segment.last, segment.times_s[0]) = (own_id(), now());
    Ok((segment.file.clone(), segment.size))
}

/// Those who have it attached keep it, and can still hand its number to others.
pub fn remove_segment(id: c_int) -> Result<()> {
    let mut segments = SEGMENTS.lock();
    segments.check_owner(id)?;
    let keyed = segments.slot(id)?.as_mut().ok_or(Refused::Wrong)?;
    (keyed.owner.key, keyed.content.is_removed) = (PRIVATE, true);
    forget_removed(&mut segments);
    Ok(())
}

pub struct Message {
    pub kind: c_long,
    pub bytes: Vec<u8>,
}

pub struct Queue {
    messages: Vec<Message>,
    senders: Waiters,
    receivers: Waiters,
    pub lasts: [c_int; 2],
    pub times_s: [u32; 2],
}

pub static QUEUES: Lock<Table<Queue>> = Lock::new(Table::new());

impl Queue {
    pub fn count(&self) -> usize {
        self.messages.len()
    }

    pub fn bytes(&self) -> usize {
        self.messages.iter().map(|message| message.bytes.len()).sum()
    }

    pub const fn room() -> usize {
        MOST_QUEUED_BYTES
    }

    fn choose(&self, wanted: c_long, turns_around: bool) -> Option<usize> {
        let kinds = || self.messages.iter().map(|message| message.kind).enumerate();
        let found = match wanted {
            0 => kinds().next(),
            1.. => kinds().find(|(_, kind)| (*kind == wanted) != turns_around),
            _ => kinds().filter(|(_, kind)| *kind <= wanted.wrapping_neg()).min_by_key(|(_, kind)| *kind),
        };
        found.map(|(at, _)| at)
    }
}

pub fn queue(key: c_int, flags: c_int) -> Result<c_int> {
    let (senders, receivers) = (Waiters::new(), Waiters::new());
    let new = Queue { messages: Vec::new(), senders, receivers, lasts: [0; 2], times_s: [0; 2] };
    QUEUES.lock().find_or_add(key, flags, |_| true, || Ok(new))
}

fn wait_for<T, R>(
    table: &Lock<Table<T>>,
    id: c_int,
    wanted: u32,
    waits: bool,
    mut attempt: impl FnMut(&mut T, Wait) -> Option<Result<R>>,
) -> Result<R> {
    table.lock().get(id, wanted)?;
    let how = |wait| if waits { wait } else { Wait::GiveUp };
    let try_once = |table: &mut Table<T>, wait| match table.get(id, wanted) {
        Ok(keyed) => attempt(&mut keyed.content, how(wait)).or_else(|| (!waits).then_some(Err(Refused::TryAgain))),
        Err(Refused::Wrong) => Some(Err(Refused::Removed)),
        Err(refused) => Some(Err(refused)),
    };
    wait_until_signal(table, try_once).unwrap_or(Err(Refused::Interrupted))
}

pub fn send(id: c_int, message: Message, flags: c_int) -> Result<()> {
    if message.kind <= 0 || message.bytes.len() > LONGEST_MESSAGE {
        return Err(Refused::Wrong);
    }
    let mut message = Some(message);
    wait_for(&QUEUES, id, WRITE, flags & DOES_NOT_WAIT == 0, |queue, wait| {
        queue.senders.leave();
        let len = message.as_ref().map_or(0, |message| message.bytes.len());
        if queue.bytes() + len > MOST_QUEUED_BYTES || queue.count() >= MOST_QUEUED_BYTES {
            queue.senders.join_if(wait);
            return None;
        }
        if queue.messages.try_reserve(1).is_err() {
            return Some(Err(Refused::NoMemory));
        }
        queue.messages.extend(message.take());
        (queue.lasts[0], queue.times_s[0]) = (own_id(), now());
        queue.receivers.wake();
        Some(Ok(()))
    })
}

pub fn receive(id: c_int, room: usize, wanted: c_long, flags: c_int) -> Result<Message> {
    const CUTS: c_int = 0o10000;
    const TURNS_AROUND: c_int = 0o20000;
    wait_for(&QUEUES, id, READ, flags & DOES_NOT_WAIT == 0, |queue, wait| {
        queue.receivers.leave();
        let Some(at) = queue.choose(wanted, flags & TURNS_AROUND != 0) else {
            queue.receivers.join_if(wait);
            return None;
        };
        if queue.messages[at].bytes.len() > room && flags & CUTS == 0 {
            return Some(Err(Refused::TooLong));
        }
        let mut message = queue.messages.remove(at);
        message.bytes.truncate(room);
        (queue.lasts[1], queue.times_s[1]) = (own_id(), now());
        queue.senders.wake();
        Some(Ok(message))
    })
}

pub fn remove_queue(id: c_int) -> Result<()> {
    let mut queue = QUEUES.lock().remove(id)?;
    queue.content.senders.wake();
    queue.content.receivers.wake();
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Change {
    pub place: usize,
    pub by: c_int,
    pub waits: bool,
    pub is_undone: bool,
}

struct Undo {
    process: c_int,
    place: usize,
    by: c_int,
}

#[derive(Clone, Copy, Default)]
pub struct Semaphore {
    pub value: c_int,
    pub last: c_int,
}

pub struct Set {
    pub semaphores: Vec<Semaphore>,
    undo: Vec<Undo>,
    waiting: Waiters,
    pub changed_s: u32,
}

pub static SETS: Lock<Table<Set>> = Lock::new(Table::new());

impl Set {
    fn note_undo(&mut self, process: c_int, change: &Change) -> Result<()> {
        let known = self.undo.iter_mut().find(|undo| undo.process == process && undo.place == change.place);
        if let Some(known) = known {
            known.by -= change.by;
            return Ok(());
        }
        self.undo.try_reserve(1).map_err(|_| Refused::NoMemory)?;
        self.undo.push(Undo { process, place: change.place, by: -change.by });
        Ok(())
    }

    fn apply(&mut self, changes: &[Change]) -> Option<Result<()>> {
        let mut values: [c_int; MOST_SEMAPHORES] = [0; MOST_SEMAPHORES];
        for (value, semaphore) in values.iter_mut().zip(&self.semaphores) {
            *value = semaphore.value;
        }
        for change in changes {
            let value = &mut values[change.place];
            let has_to_wait = if change.by == 0 { *value != 0 } else { *value + change.by < 0 };
            if has_to_wait {
                return (!change.waits).then_some(Err(Refused::TryAgain));
            }
            *value += change.by;
            if *value > HIGHEST_VALUE {
                return Some(Err(Refused::TooLarge));
            }
        }
        let process = own_id();
        for change in changes {
            if change.is_undone
                && change.by != 0
                && let Err(refused) = self.note_undo(process, change)
            {
                return Some(Err(refused));
            }
            self.semaphores[change.place] = Semaphore { value: values[change.place], last: process };
        }
        self.changed_s = now();
        self.waiting.wake();
        Some(Ok(()))
    }

    pub fn set_all(&mut self, values: impl Iterator<Item = (usize, c_int)>) -> Result<()> {
        for (place, value) in values {
            if !(0..=HIGHEST_VALUE).contains(&value) {
                return Err(Refused::TooLarge);
            }
            *self.semaphores.get_mut(place).ok_or(Refused::Wrong)? = Semaphore { value, last: own_id() };
            self.undo.retain(|undo| undo.place != place);
        }
        self.changed_s = now();
        self.waiting.wake();
        Ok(())
    }
}

pub fn set(key: c_int, count: usize, flags: c_int) -> Result<c_int> {
    let make = || {
        if !(1..=MOST_SEMAPHORES).contains(&count) {
            return Err(Refused::Wrong);
        }
        let mut semaphores = Vec::new();
        semaphores.try_reserve_exact(count).map_err(|_| Refused::NoMemory)?;
        semaphores.resize(count, Semaphore::default());
        Ok(Set { semaphores, undo: Vec::new(), waiting: Waiters::new(), changed_s: 0 })
    };
    SETS.lock().find_or_add(key, flags, |known| count <= known.semaphores.len(), make)
}

fn change_until(id: c_int, wanted: u32, changes: &[Change], end_ms: u64) -> Result<()> {
    const LOOK_AGAIN_MS: u64 = 1;
    loop {
        match SETS.lock().get(id, wanted).map(|set| set.content.apply(changes)) {
            Ok(Some(result)) => return result,
            Ok(None) => {}
            Err(Refused::Wrong) => return Err(Refused::Removed),
            Err(refused) => return Err(refused),
        }
        if timer::ms() >= end_ms {
            return Err(Refused::TryAgain);
        }
        if is_interrupted() {
            return Err(Refused::Interrupted);
        }
        task::sleep_ms(LOOK_AGAIN_MS);
    }
}

pub fn change(id: c_int, changes: &[Change], end_ms: Option<u64>) -> Result<()> {
    let wanted = if changes.iter().any(|change| change.by != 0) { WRITE } else { READ };
    let highest = changes.iter().map(|change| change.place).max().ok_or(Refused::Wrong)?;
    if highest >= SETS.lock().get(id, wanted)?.content.semaphores.len() {
        return Err(Refused::TooLarge);
    }
    if let Some(end_ms) = end_ms {
        return change_until(id, wanted, changes, end_ms);
    }
    wait_for(&SETS, id, wanted, true, |set, wait| {
        set.waiting.leave();
        let result = set.apply(changes);
        if result.is_none() {
            set.waiting.join_if(wait);
        }
        result
    })
}

pub fn remove_set(id: c_int) -> Result<()> {
    SETS.lock().remove(id)?.content.waiting.wake();
    Ok(())
}

pub fn end_process(process: c_int) {
    for keyed in SETS.lock().all() {
        let set = &mut keyed.content;
        let undone = set.undo.extract_if(.., |undo| undo.process == process);
        let mut has_any = false;
        for Undo { place, by, .. } in undone {
            let value = &mut set.semaphores[place].value;
            *value = (*value + by).clamp(0, HIGHEST_VALUE);
            has_any = true;
        }
        if has_any {
            set.waiting.wake();
        }
    }
}

pub fn forget(task: *mut Task) {
    SETS.lock().all().for_each(|keyed| keyed.content.waiting.forget(task));
    for keyed in QUEUES.lock().all() {
        keyed.content.senders.forget(task);
        keyed.content.receivers.forget(task);
    }
}
