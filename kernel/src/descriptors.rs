mod channels;
mod epoll;
mod event;
mod file;
pub mod handles;
mod kinds;
pub mod listing;
pub mod options;
pub mod pcm;
pub mod polling;
pub mod programs;
mod signal_file;
pub mod socket_programs;
mod sockets;
pub mod sound;
#[cfg(test)]
mod tests;
pub mod transfer;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::ipc::file_lock::{self, Place};
use crate::lock::Lock;
use crate::processes::limits::{self, Limit};
use crate::processes::{MOST as MOST_PROCESSES, Process};
use crate::task::Task;
use crate::wait::Wait;
use crate::{log, memory_files};
pub use file::set_times;
use kinds::Kind;
pub use kinds::{FAILED, HAS_FAILED, HUNG_UP, Outcome, PEER_WRITES_NO_MORE, Refusal, Step, TO_READ, TO_WRITE};
pub use listing::{count_streams, numbers, print_all, report};
pub use programs::{code, end, end_at_exec, fork, has_console, process_of, start};
pub use sockets::signal_local_change;
pub use transfer::wait_until_done;

pub const MOST: usize = 1024;
/// For programs of this system the first three are the console, unless something else is there. Linux programs have
/// them open like any other, and count on getting the lowest number that is free.
fn first_new(process: Process) -> usize {
    if process.is_linux() { 0 } else { CONSOLES }
}
const CONSOLES: usize = 3;

/// What `dup`, `fork` and passing a descriptor to another process share.
pub struct Open {
    id: u64,
    kind: Kind,
    waits: AtomicBool,
    /// Moves when there is something new to report to those that ask only for changes.
    changes: AtomicU32,
    owner: AtomicI32,
    signals_changes: AtomicBool,
}

#[derive(Clone)]
struct Descriptor {
    open: Arc<Open>,
    ends_at_exec: bool,
}

struct Table(Vec<Option<Descriptor>>);

static TABLES: [Lock<Table>; MOST_PROCESSES] = [const { Lock::new(Table(Vec::new())) }; MOST_PROCESSES];

impl Open {
    fn new(kind: Kind, waits: bool) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            id: NEXT.fetch_add(1, Relaxed),
            kind,
            waits: AtomicBool::new(waits),
            changes: AtomicU32::new(0),
            owner: AtomicI32::new(0),
            signals_changes: AtomicBool::new(false),
        })
    }

    fn waits(&self) -> bool {
        self.waits.load(Relaxed)
    }

    fn wait(&self) -> Wait {
        if self.waits() { Wait::Join } else { Wait::GiveUp }
    }

    fn lock_place(&self) -> Place<'_> {
        if let Kind::File(file) = &self.kind { Place::File(file.path().bytes()) } else { Place::Opening(self.id) }
    }

    fn note_change(&self) {
        self.changes.fetch_add(1, Relaxed);
    }

    fn can_signal(&self) -> bool {
        match &self.kind {
            Kind::Pipe(_) | Kind::Terminal(_) => true,
            Kind::Socket(socket) => socket.local_end().is_some(),
            _ => false,
        }
    }

    fn owner_to_signal(&self) -> Option<c_int> {
        self.signals_changes.load(Relaxed).then(|| self.owner.load(Relaxed)).filter(|&owner| owner != 0)
    }

    fn ready(&self, process: Process, wanted: u32) -> u32 {
        const NOT_POLLED: u32 = 0x20;
        let file = self.kind.file();
        if !file.is_polled() {
            return NOT_POLLED;
        }
        // At the end of a pipe Linux tells that, and not that there is something to read.
        let is_only_ended = process.is_linux() && file.is_only_ended();
        let can_read = wanted & TO_READ != 0 && file.can_read(process) && !is_only_ended;
        let can_write = wanted & TO_WRITE != 0 && file.can_write(process);
        let ready: u32 =
            [(TO_READ, can_read), (TO_WRITE, can_write)].iter().filter(|(_, is_so)| *is_so).map(|(bit, _)| bit).sum();
        ready | file.ended() & (wanted | HAS_FAILED | HUNG_UP)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        file_lock::end_opening(self.id);
    }
}

impl Table {
    fn get(&self, number: usize) -> Option<&Descriptor> {
        self.0.get(number)?.as_ref()
    }

    fn used_from(&self, start: usize) -> impl Iterator<Item = (usize, &Descriptor)> {
        self.0.iter().enumerate().skip(start).filter_map(|(number, place)| Some((number, place.as_ref()?)))
    }

    fn make_room(&mut self, number: usize) -> Option<()> {
        if number >= MOST {
            return None;
        }
        let missing = (number + 1).saturating_sub(self.0.len());
        self.0.try_reserve(missing).ok()?;
        self.0.resize_with(self.0.len() + missing, || None);
        Some(())
    }

    fn free_from(&self, start: usize, process: Process) -> impl Iterator<Item = usize> {
        (start..end_of_numbers(process)).filter(|&number| self.get(number).is_none())
    }

    fn add(&mut self, process: Process, start: usize, descriptor: Descriptor) -> Result<c_int, Descriptor> {
        let number = self.free_from(start, process).next();
        match number.filter(|&number| self.make_room(number).is_some()) {
            Some(number) => {
                self.0[number] = Some(descriptor);
                Ok(number as c_int)
            }
            None => Err(descriptor),
        }
    }
}

pub fn forget(task: *mut Task) {
    epoll::forget(task);
    event::forget(task);
}

fn table(process: Process) -> &'static Lock<Table> {
    &TABLES[process.slot()]
}

/// The limit of Linux is for the numbers. A program that had more files before it was lowered can still open others in the
/// gaps below it.
fn end_of_numbers(process: Process) -> usize {
    let most = usize::try_from(limits::get(process, Limit::Files)).unwrap_or(MOST);
    most.saturating_add(first_new(process)).min(MOST)
}

fn index(number: c_int) -> Option<usize> {
    usize::try_from(number).ok().filter(|&number| number < MOST)
}

fn report_full(process: Process) {
    static REPORTS: AtomicU32 = AtomicU32::new(0);
    if REPORTS.fetch_add(1, Relaxed) < 4 {
        log!("[fd] pid {} is out of descriptors: {} held", process.id(), table(process).lock().used_from(0).count());
    }
}

/// Closing a file can sleep, so what leaves a table, or is refused by it as here, is dropped after the lock is free.
fn add_from(process: Process, start: usize, open: Arc<Open>, ends_at_exec: bool) -> Option<c_int> {
    let added = table(process).lock().add(process, start, Descriptor { open, ends_at_exec });
    if added.is_err() {
        report_full(process);
    }
    added.ok()
}

fn add(process: Process, open: Arc<Open>, ends_at_exec: bool) -> Option<c_int> {
    add_from(process, first_new(process), open, ends_at_exec)
}

fn add_pair(process: Process, kinds: [Kind; 2], waits: bool, ends_at_exec: bool) -> Option<[c_int; 2]> {
    if table(process).lock().free_from(first_new(process), process).nth(1).is_none() {
        report_full(process);
        return None;
    }
    let [first, second] = kinds.map(|kind| Open::new(kind, waits));
    let first = add(process, first, ends_at_exec)?;
    let second = add(process, second, ends_at_exec);
    if second.is_none() {
        close(process, first);
    }
    Some([first, second?])
}

fn get(process: Process, number: c_int) -> Option<Arc<Open>> {
    Some(table(process).lock().get(index(number)?)?.open.clone())
}

pub fn memory_file_of(process: Process, number: c_int) -> Option<memory_files::Shared> {
    match &get(process, number)?.kind {
        Kind::Memory(file) => Some(memory_files::Shared::new(file.file())),
        _ => None,
    }
}

fn own(number: c_int) -> Option<Arc<Open>> {
    get(Process::current()?, number)
}

fn change(process: Process, number: c_int, change: impl FnOnce(&mut Descriptor)) -> Option<()> {
    table(process).lock().0.get_mut(index(number)?)?.as_mut().map(change)
}

fn give_up(process: Process, descriptor: Descriptor) {
    file_lock::end_ranges(descriptor.open.lock_place(), process.id());
}

fn close(process: Process, number: c_int) -> Option<()> {
    let descriptor = table(process).lock().0.get_mut(index(number)?)?.take()?;
    give_up(process, descriptor);
    Some(())
}

fn duplicate(process: Process, from: c_int, to: usize, ends_at_exec: bool) -> Option<c_int> {
    let open = get(process, from).filter(|_| to < end_of_numbers(process))?;
    let before = {
        let mut table = table(process).lock();
        table.make_room(to)?;
        table.0[to].replace(Descriptor { open, ends_at_exec })
    };
    if let Some(before) = before {
        give_up(process, before);
    }
    Some(to as c_int)
}

fn close_all(process: Process, is_wanted: impl Fn(&Descriptor) -> bool) {
    let take_next = || {
        let mut table = table(process).lock();
        table.0.iter_mut().find(|place| place.as_ref().is_some_and(&is_wanted))?.take()
    };
    while let Some(descriptor) = take_next() {
        give_up(process, descriptor);
    }
}

fn copy_all(child: Process, parent: Process) -> Option<()> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(table(parent).lock().0.len()).ok()?;
    copy.extend(table(parent).lock().0.iter().take(copy.capacity()).cloned());
    let before = core::mem::replace(&mut table(child).lock().0, copy);
    drop(before);
    Some(())
}

fn count(process: Process, is_wanted: impl Fn(&Arc<Open>) -> bool) -> usize {
    table(process).lock().used_from(0).filter(|(_, descriptor)| is_wanted(&descriptor.open)).count()
}

fn all_open(process: Process, is_wanted: impl Fn(&Arc<Open>) -> bool) -> impl Iterator<Item = (c_int, Arc<Open>)> {
    let mut start = 0;
    core::iter::from_fn(move || {
        let table = table(process).lock();
        let (number, descriptor) = table.used_from(start).find(|(_, descriptor)| is_wanted(&descriptor.open))?;
        start = number + 1;
        Some((number as c_int, descriptor.open.clone()))
    })
}
