use core::ffi::{CStr, c_int, c_long, c_uint, c_ulong};

use super::channels::{BothEnds, Pipe, Terminal, Watches};
use super::epoll::Epoll;
use super::event::{Event, Timer};
use super::file::{Access, MemoryFile, RegularFile, Seek, set_times};
use super::handles::{Buffer, Console, Program};
pub use super::kinds::NoCount;
use super::kinds::{Kind, Outcome};
use super::pcm::{Device, Mixer};
use super::signal_file::Signals;
pub use super::sockets::State;
use super::sound::Sound;
use super::*;
use crate::camera::Handle;
use crate::files::open_path::OpenPath;
use crate::files::{self, Path, watch};
use crate::guests;
use crate::ipc::file_lock::{Owner, READ_RANGE, WRITE_RANGE};
use crate::ipc::{named_pipe, pipe, terminal};
use crate::lock::with_interrupts;
use crate::render_node::{self, Node};
use crate::signals::Signal;
use crate::timer::Deadline;
use crate::usb;
use crate::wait::is_interrupted;
use crate::{memory_files, signals, task};
use abi::epoll_event;

const O_WRONLY: c_int = 1;
/// Programs of this system open every file to read, too, so their calls have no flag for this.
pub const NOT_TO_READ: c_int = 1 << 30;
pub const FLUSHED: c_int = 1 << 29;
const O_APPEND: c_int = 2;
const O_TRUNC: c_int = 4;
const O_CREAT: c_int = 8;
const O_CLOEXEC: c_int = 0x10;

const F_DUPFD: c_int = 0;
const F_GETFD: c_int = 1;
const F_SETFD: c_int = 2;
const F_DUPFD_CLOEXEC: c_int = 1030;

pub fn code(outcome: Outcome) -> c_long {
    outcome.map_or_else(Refusal::code, |len| len as c_long)
}

pub fn add_own(kind: Kind, waits: bool, ends_at_exec: bool) -> Option<c_int> {
    add(Process::current()?, Open::new(kind, waits), ends_at_exec)
}

fn number_in_path(path: &[u8]) -> Option<usize> {
    let digits = path.strip_prefix(b"/dev/pts/")?;
    digits.iter().all(u8::is_ascii_digit).then_some(())?;
    str::from_utf8(digits).ok()?.parse().ok()
}

fn open_file(path: &[u8], flags: c_int) -> Option<RegularFile> {
    let (may_write, appends) = (flags & O_WRONLY != 0, flags & O_APPEND != 0);
    let (found, place) = files::status_and_place(path).map_or((None, None), |(status, place)| (Some(status), place));
    let place = if found.is_none() {
        (flags & O_CREAT != 0).then_some(())?;
        files::write(path, &[]).ok()?;
        files::status_and_place(path).ok()?.1
    } else {
        place
    };
    let is_cut = found.is_some() && may_write && flags & O_TRUNC != 0;
    let size = found.as_ref().filter(|_| !is_cut).map_or(0, |status| status.size);
    let is_flushed = flags & FLUSHED != 0;
    let access = Access { may_read: flags & NOT_TO_READ == 0, may_write, appends, is_flushed, is_link_itself: false };
    let file = RegularFile::new(OpenPath::at(path, place)?, if appends { size } else { 0 }, access);
    let file = file.tells_watchers(found.is_some_and(|status| status.is_directory()));
    if is_cut {
        files::write(path, &[]).ok()?;
    }
    Some(file)
}

pub fn terminal_in_path(path: &[u8]) -> Option<c_int> {
    let terminal = number_in_path(path).filter(|&terminal| terminal::exists(terminal))?;
    c_int::try_from(terminal).ok()
}

fn open_terminal(terminal: usize) -> Option<Kind> {
    Some(Kind::Terminal(Terminal::open_program_side(terminal)?))
}

pub fn open_place(path: &Path, is_link_itself: bool) -> Option<c_int> {
    let access = Access { may_read: false, may_write: false, appends: false, is_flushed: false, is_link_itself };
    let place = if is_link_itself { OpenPath::without_inode(path.bytes()) } else { OpenPath::new(path.bytes()) };
    add_own(Kind::File(RegularFile::new(place?, 0, access)), true, false)
}

/// What `/dev/tty` means: the terminal of the session, or the window in which the program was started.
pub fn open_own_terminal() -> Option<c_int> {
    let process = Process::current()?;
    match process.terminal() {
        Some(terminal) => add_own(open_terminal(terminal)?, true, false),
        None => (process.has_window_as_terminal() && has_console(process)).then(open_console)?,
    }
}

fn open_alsa(name: &[u8]) -> Option<Kind> {
    Some(match name {
        b"controlC0" if crate::audio::is_there() => Kind::Mixer(Mixer),
        b"pcmC0D0p" => Kind::Pcm(Device::open(false)?),
        b"pcmC0D0c" => Kind::Pcm(Device::open(true)?),
        _ => return None,
    })
}

pub fn open(path: &CStr, flags: c_int) -> Option<c_int> {
    let path = path.to_bytes();
    let kind = if path == render_node::PATH {
        Kind::Node(Node::open()?)
    } else if path == guests::PATH {
        Kind::Guests(guests::Handle::open()?)
    } else if path == b"/dev/dsp" {
        Kind::Sound(Sound::open(flags & NOT_TO_READ == 0, flags & O_WRONLY != 0)?)
    } else if let Some(digits) = path.strip_prefix(b"/dev/bus/usb/001/") {
        let number = str::from_utf8(digits).ok()?.parse().ok()?;
        Kind::Usb(usb::xhci::programs::Device::open(number)?)
    } else if path == b"/dev/video0" {
        Kind::Camera(Handle::open()?)
    } else if let Some(name) = path.strip_prefix(b"/dev/snd/") {
        open_alsa(name)?
    } else if path == b"/dev/ptmx" {
        Kind::Terminal(Terminal::open()?)
    } else if path.starts_with(b"/dev/pts/") {
        open_terminal(number_in_path(path)?)?
    } else {
        Kind::File(open_file(path, flags)?)
    };
    add_own(kind, true, flags & O_CLOEXEC != 0)
}

pub fn is_same_opening(first: c_int, second: c_int) -> bool {
    own(first).zip(own(second)).is_some_and(|(first, second)| Arc::ptr_eq(&first, &second))
}

fn on_file<T>(number: c_int, run: impl FnOnce(&RegularFile) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::File(file) => Some(run(file)),
        _ => None,
    }
}

fn on_memory<T>(number: c_int, run: impl FnOnce(&MemoryFile) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Memory(file) => Some(run(file)),
        _ => None,
    }
}

fn on_timer<T>(number: c_int, run: impl FnOnce(&Timer) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Timer(timer) => Some(run(timer)),
        _ => None,
    }
}

fn on_watches<T>(number: c_int, run: impl FnOnce(&Watches) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Watches(watches) => Some(run(watches)),
        _ => None,
    }
}

fn on_epoll<T>(number: c_int, run: impl FnOnce(&Epoll) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Epoll(epoll) => Some(run(epoll)),
        _ => None,
    }
}

fn program(number: c_int) -> Option<Process> {
    match own(number)?.kind {
        Kind::Program(Program(id)) => Process::find(id),
        _ => None,
    }
}

pub fn seek(number: c_int, offset: c_long, from: c_int) -> Option<c_long> {
    match &own(number)?.kind {
        Kind::File(file) => file.seek(offset, from),
        Kind::Memory(file) => file.seek(offset, from),
        _ => None,
    }
}

pub fn resize(number: c_int, size: c_long) -> Option<()> {
    let size = u64::try_from(size).ok()?;
    match &own(number)?.kind {
        Kind::File(file) => file.resize(size),
        Kind::Memory(file) => file.file().resize(size),
        _ => None,
    }
}

pub fn may_write(number: c_int) -> bool {
    on_file(number, |file| file.access().may_write).unwrap_or(true)
}

pub fn inner_number(number: c_int) -> Option<c_int> {
    match &own(number)?.kind {
        Kind::Terminal(terminal) => Some(terminal.number()),
        Kind::Memory(file) => Some(file.file().index()),
        _ => None,
    }
}

pub fn dup2(from: c_int, to: c_int) -> Option<c_int> {
    let process = Process::current()?;
    get(process, from)?;
    let place = index(to)?;
    if from == to { Some(to) } else { duplicate(process, from, place, false) }
}

pub fn control(number: c_int, command: c_int, argument: c_long) -> Option<c_int> {
    let process = Process::current()?;
    let open = get(process, number).or_else(|| {
        let is_console = !process.is_linux() && (0..CONSOLES as c_int).contains(&number);
        is_console.then(|| Open::new(Kind::Console(Console), true))
    })?;
    match command {
        F_GETFD => {
            let mut ends_at_exec = false;
            change(process, number, |descriptor| ends_at_exec = descriptor.ends_at_exec);
            Some(ends_at_exec.into())
        }
        F_SETFD => {
            change(process, number, |descriptor| descriptor.ends_at_exec = argument & 1 != 0);
            Some(0)
        }
        F_DUPFD | F_DUPFD_CLOEXEC => {
            let start = usize::try_from(argument).unwrap_or(0).max(first_new(process));
            add_from(process, start, open, command == F_DUPFD_CLOEXEC)
        }
        _ => None,
    }
}

pub fn close_range(first: c_uint, last: c_uint, flags: c_int) -> Option<()> {
    const UNTIL_EXEC: c_int = 4;
    const NOT_SHARED: c_int = 2;
    if flags & !(UNTIL_EXEC | NOT_SHARED) != 0 {
        return None;
    }
    let keeps_until_exec = flags & UNTIL_EXEC != 0;
    let process = Process::current().filter(|_| first <= last)?;
    for number in first as c_int..=last.min(MOST as c_uint - 1) as c_int {
        if keeps_until_exec {
            change(process, number, |descriptor| descriptor.ends_at_exec = true);
        } else {
            close(process, number);
        }
    }
    Some(())
}

pub fn pipe_index(number: c_int, writes: bool) -> Option<usize> {
    if let Kind::Pipe(pipe) = &own(number)?.kind { pipe.end_to(writes) } else { None }
}

pub fn move_between_pipes(from: c_int, to: c_int, most: c_ulong, removes: bool) -> Option<usize> {
    transfer::move_between_pipes(Process::current()?, from, to, most as usize, removes)
}

pub fn send_signal(number: c_int, signal: c_int) -> Option<()> {
    let process = program(number).filter(|process| !process.has_ended())?;
    signals::send_or_end(process, Signal::new(signal)?);
    Some(())
}

pub fn take_from(number: c_int, other: c_int) -> Option<c_int> {
    let process = program(number).filter(|process| !process.has_ended())?;
    add(Process::current()?, get(process, other)?, false)
}

#[derive(Clone, Copy)]
pub enum Sort {
    File,
    Memory,
    Terminal,
    Console,
    Node,
    Mixer,
    Pcm { records: bool },
    Camera,
    Usb,
    Guests,
    Socket(State),
    Other,
}

pub fn sort(number: c_int) -> Option<Sort> {
    Some(match &own(number)?.kind {
        Kind::File(_) => Sort::File,
        Kind::Memory(_) => Sort::Memory,
        Kind::Terminal(_) => Sort::Terminal,
        Kind::Console(_) => Sort::Console,
        Kind::Node(_) => Sort::Node,
        Kind::Mixer(_) => Sort::Mixer,
        Kind::Pcm(device) => Sort::Pcm { records: device.records() },
        Kind::Camera(_) => Sort::Camera,
        Kind::Usb(_) => Sort::Usb,
        Kind::Guests(_) => Sort::Guests,
        Kind::Socket(socket) => Sort::Socket(socket.state()),
        _ => Sort::Other,
    })
}

pub fn next_records(number: c_int, room: usize) -> Option<Option<alloc::vec::Vec<u8>>> {
    on_file(number, |file| file.next_records(room))
}

pub fn is_deleted(number: c_int) -> bool {
    on_file(number, |file| crate::files::status(file.path().name().bytes(), true).is_err()).unwrap_or(false)
}

pub fn memory_size(number: c_int) -> Option<u64> {
    on_memory(number, |file| file.file().info().size)
}

pub fn read_memory_at(number: c_int, out: &mut [u8], offset: u64) -> Option<usize> {
    on_memory(number, |file| file.file().read(offset, out))
}

pub fn write_memory_at(number: c_int, data: &[u8], offset: u64) -> Option<()> {
    on_memory(number, |file| file.file().write(offset, data)).flatten()
}

pub fn number_on_program_side(number: c_int) -> Option<c_int> {
    inner_number(number)
        .filter(|inner| matches!(sort(number), Some(Sort::Terminal)) && inner % 2 == 1)
        .map(|inner| inner / 2)
}

pub fn terminal_index(number: c_int) -> Option<usize> {
    let inner = inner_number(number).filter(|_| matches!(sort(number), Some(Sort::Terminal)))?;
    usize::try_from(inner / 2).ok()
}

pub fn terminal_number(number: c_int) -> Option<c_int> {
    inner_number(number)
        .filter(|inner| matches!(sort(number), Some(Sort::Terminal)) && inner % 2 == 0)
        .map(|inner| inner / 2)
}

pub fn access(number: c_int) -> Option<Access> {
    let both = Access { may_read: true, may_write: true, appends: false, is_flushed: false, is_link_itself: false };
    Some(match &own(number)?.kind {
        Kind::File(file) => file.access(),
        Kind::Pipe(pipe) => Access { may_read: !pipe.is_write_end(), may_write: pipe.is_write_end(), ..both },
        _ => both,
    })
}

pub fn waits(number: c_int) -> bool {
    own(number).is_none_or(|open| open.waits())
}

pub fn set_waits(number: c_int, waits: bool) -> Option<()> {
    own(number).map(|open| open.waits.store(waits, Relaxed))
}

pub fn signals_changes(number: c_int) -> bool {
    own(number).is_some_and(|open| open.signals_changes.load(Relaxed))
}

pub fn set_signals_changes(number: c_int, signals: bool) -> Option<()> {
    let open = own(number).filter(|open| !signals || open.can_signal())?;
    epoll::ANY_SIGNALS.fetch_or(signals, Relaxed);
    open.signals_changes.store(signals, Relaxed);
    Some(())
}

pub fn append_from_now_on(number: c_int, appends: bool) {
    _ = on_file(number, |file| file.append_from_now_on(appends));
}

pub fn owner(number: c_int) -> Option<c_int> {
    own(number).map(|open| open.owner.load(Relaxed))
}

pub fn set_owner(number: c_int, owner: c_int) -> Option<()> {
    own(number).map(|open| open.owner.store(owner, Relaxed))
}

pub fn set_ends_at_exec(number: c_int, ends_at_exec: bool) -> Option<()> {
    change(Process::current()?, number, |descriptor| descriptor.ends_at_exec = ends_at_exec)
}

pub fn open_console() -> Option<c_int> {
    add_from(Process::current()?, 0, Open::new(Kind::Console(Console), true), false)
}

pub fn unread(number: c_int) -> Option<Result<usize, NoCount>> {
    let process = Process::current()?;
    Some(get(process, number)?.kind.file().unread(process))
}

pub fn leads_elsewhere(process: Process, number: c_int) -> bool {
    get(process, number).is_some_and(|open| matches!(open.kind, Kind::Pipe(_) | Kind::File(_) | Kind::Memory(_)))
}

pub fn ready(process: Process, number: c_int, wanted: u32) -> u32 {
    const NOT_OPEN: u32 = 0x20;
    get(process, number).map_or(NOT_OPEN, |open| open.ready(process, wanted))
}

pub fn target_of_own(number: c_int) -> Option<Path> {
    target_of(Process::current()?, number)
}

pub fn target_of(process: Process, number: c_int) -> Option<Path> {
    let open = get(process, number)?;
    let kind = match &open.kind {
        Kind::File(file) => return Some(file.path().name()),
        Kind::Terminal(end) if end.0 % 2 == 1 => {
            return Path::new(&[b"/dev/pts/", alloc::format!("{}", end.0 / 2).as_bytes()]).ok();
        }
        Kind::Terminal(_) => return Path::new(&[b"/dev/ptmx"]).ok(),
        Kind::Console(_) => return Path::new(&[b"/dev/console"]).ok(),
        Kind::Sound(_) => return Path::new(&[b"/dev/dsp"]).ok(),
        Kind::Mixer(_) => return Path::new(&[b"/dev/snd/controlC0"]).ok(),
        Kind::Camera(_) => return Path::new(&[b"/dev/video0"]).ok(),
        Kind::Guests(guests::Handle::System) => return Path::new(&[guests::PATH]).ok(),
        Kind::Usb(device) => {
            return Path::new(&[b"/dev/bus/usb/001/", alloc::format!("{:03}", device.number).as_bytes()]).ok();
        }
        Kind::Pcm(device) => {
            let name: &[u8] = if device.records() { b"/dev/snd/pcmC0D0c" } else { b"/dev/snd/pcmC0D0p" };
            return Path::new(&[name]).ok();
        }
        Kind::Socket(_) => "socket",
        Kind::Pipe(_) | Kind::BothEnds(_) => "pipe",
        _ => "anon_inode",
    };
    Path::new(&[alloc::format!("{kind}:[{}]", open.id).as_bytes()]).ok()
}

/// Leads to the file even when it has another name by now, or none.
pub fn path_of(number: c_int) -> Option<Path> {
    on_file(number, |file| Path::clone(file.path()))
}

pub fn is_link_itself(number: c_int) -> bool {
    on_file(number, |file| file.access().is_link_itself).unwrap_or(false)
}

pub struct Lockable(Arc<Open>);

pub fn lockable(number: c_int) -> Option<Lockable> {
    own(number).map(Lockable)
}

impl Lockable {
    pub fn place(&self) -> Place<'_> {
        self.0.lock_place()
    }

    pub fn owner(&self) -> Owner {
        Owner::Opening(self.0.id)
    }

    pub fn allows(&self, kind: c_int) -> bool {
        let Kind::File(file) = &self.0.kind else { return true };
        let Access { may_read, may_write, .. } = file.access();
        match kind {
            READ_RANGE => may_read,
            WRITE_RANGE => may_write,
            _ => true,
        }
    }
}

pub fn name_of(number: c_int) -> Option<Path> {
    on_file(number, |file| file.path().name())
}

pub fn file_of(number: c_int) -> Option<Arc<OpenPath>> {
    on_file(number, |file| file.path().clone())
}

pub fn read_at(number: c_int, out: &mut [u8], offset: c_long) -> Option<usize> {
    let offset = u64::try_from(offset).ok()?;
    on_file(number, |file| file.read_at(offset, out)).flatten()
}

pub fn write_at(number: c_int, data: &[u8], offset: c_long) -> Outcome {
    let place = Process::current().zip(u64::try_from(offset).ok());
    let (process, offset) = place.ok_or(Refusal::Failed)?;
    on_file(number, |file| file.write_at(process, offset, data)).ok_or(Refusal::Failed)?
}

pub fn send_file(to: c_int, from: c_int, offset: Option<&mut u64>, most: usize) -> Option<Outcome> {
    let process = Process::current().filter(|_| own(from).is_some() && own(to).is_some())?;
    Some(transfer::copy(process, to, from, offset, most))
}

pub fn new_pipe(flags: c_int) -> Option<[c_int; 2]> {
    const O_DIRECT: c_int = 0x4000;
    let ends = Pipe::pair(flags & O_DIRECT != 0)?.map(Kind::Pipe);
    add_pair(Process::current()?, ends, true, flags & O_CLOEXEC != 0)
}

fn named(key: &[u8]) -> Option<usize> {
    named_pipe::make(key)?;
    let index = named_pipe::find(key)?;
    pipe::start_anew(index);
    Some(index)
}

pub fn new_end(key: &[u8], is_write_end: bool) -> Option<Pipe> {
    Some(Pipe::open(named(key)?, is_write_end))
}

pub fn open_both_ends(key: &[u8]) -> Option<c_int> {
    add_own(Kind::BothEnds(BothEnds::open(named(key)?)), true, false)
}

pub fn add_end(end: Pipe) -> Option<c_int> {
    add_own(Kind::Pipe(end), true, false)
}

pub fn meets_other_end(end: &Pipe) -> bool {
    const LOOK_AGAIN_MS: u64 = 5;
    // A task that is ended while it waits never drops the end that it opened, unless it seems to hold a lock.
    task::count_lock(1);
    while !end.has_met_other_end() && !is_interrupted() {
        with_interrupts(|| task::sleep_ms(LOOK_AGAIN_MS));
    }
    task::count_lock(-1);
    end.has_met_other_end()
}

/// Reading from a pipe waits for its first writer, but writing to one without a reader fails, so the writer waits here.
pub fn open_named_pipe(path: &[u8], is_write_end: bool) -> Option<c_int> {
    let end = Pipe::open(named_pipe::find(path)?, is_write_end);
    (!is_write_end || meets_other_end(&end)).then(|| add_end(end))?
}

pub fn new_memory_file(name: &[u8]) -> Option<c_int> {
    add_own(Kind::Memory(MemoryFile::new(memory_files::File::new(name)?)), true, false)
}

pub fn watch_path(number: c_int, path: &[u8], mask: u32) -> Option<Result<c_int, watch::Refused>> {
    on_watches(number, |watches| watches.add(path, mask)).flatten()
}

pub fn read_terminal(number: c_int, out: &mut [u8]) -> Option<usize> {
    transfer::wait_until_done(|| terminal::read(number, out, Wait::Join)).ok()
}

pub fn epoll_events(number: c_int, out: &mut [epoll_event]) -> c_int {
    let taken = Process::current().and_then(|process| on_epoll(number, |epoll| epoll.take_events(process, out)));
    taken.map_or(-1, |count| count as c_int)
}

pub fn process_of(number: c_int) -> Option<c_int> {
    match own(number)?.kind {
        Kind::Program(Program(id)) => Some(id),
        _ => None,
    }
}

pub fn start(process: Process, is_linux: bool) {
    end(process);
    for number in 0..if is_linux { CONSOLES } else { 0 } {
        add_from(process, number, Open::new(Kind::Console(Console), true), false);
    }
}

pub fn has_console(process: Process) -> bool {
    table(process).lock().used_from(0).any(|(_, descriptor)| matches!(descriptor.open.kind, Kind::Console(_)))
}

pub fn fork(child: Process, parent: Process) -> Option<()> {
    copy_all(child, parent)
}

pub fn end_at_exec(process: Process) {
    close_all(process, |descriptor| descriptor.ends_at_exec);
}

pub fn end(process: Process) {
    close_all(process, |_| true);
}

pub fn is_file(number: c_int) -> Option<()> {
    on_file(number, |_| ())
}

pub fn set_times_of(number: c_int, read: c_long, modified: c_long) -> Option<()> {
    on_file(number, |file| set_times(file.path().bytes(), read, modified)).flatten()
}

pub fn close_own(number: c_int) -> Option<()> {
    close(Process::current()?, number)
}

pub fn dup3(from: c_int, to: c_int, ends_at_exec: bool) -> Option<c_int> {
    let process = Process::current().filter(|_| from != to)?;
    duplicate(process, from, index(to)?, ends_at_exec)
}

pub fn seal(number: c_int, more: u32) -> Option<u32> {
    on_memory(number, |file| file.file().seal(more)).flatten()
}

pub fn new_timer() -> Option<c_int> {
    add_own(Kind::Timer(Timer::new()), true, false)
}

pub fn set_timer(number: c_int, first: Option<Deadline>, interval_ns: u64) -> Option<()> {
    on_timer(number, |timer| timer.set(first, interval_ns))
}

pub fn timer_interval_and_left_ns(number: c_int) -> Option<[u64; 2]> {
    on_timer(number, Timer::interval_and_left_ns)
}

pub fn follow_the_clock(number: c_int, follows: bool) {
    on_timer(number, |timer| timer.follow_the_clock(follows));
}

pub fn follows_the_clock(number: c_int) -> bool {
    on_timer(number, Timer::follows_the_clock).unwrap_or(false)
}

pub fn read_signals(number: Option<c_int>, wanted: u64) -> Option<c_int> {
    signals::want_by_descriptor(Process::current()?, wanted);
    let Some(number) = number else { return add_own(Kind::Signals(Signals::new(wanted)), true, false) };
    let Kind::Signals(file) = &own(number)?.kind else { return None };
    file.change(wanted);
    Some(number)
}

pub fn new_event(value: c_uint, flags: c_int) -> Option<c_int> {
    const GIVES_ONE: c_int = 1;
    const ENDS_AT_EXEC: c_int = 2;
    const DOES_NOT_WAIT: c_int = 4;
    let event = Event::new(value, flags & GIVES_ONE != 0)?;
    add_own(Kind::Event(event), flags & DOES_NOT_WAIT == 0, flags & ENDS_AT_EXEC != 0)
}

pub fn new_watches() -> Option<c_int> {
    add_own(Kind::Watches(Watches::new()?), true, false)
}

pub fn stop_watching(number: c_int, id: c_int) -> Option<()> {
    on_watches(number, |watches| watches.remove(id)).flatten()
}

pub fn new_epoll() -> Option<c_int> {
    add_own(Kind::Epoll(Epoll::new()), true, false)
}

pub fn has_free_number() -> bool {
    let is_free = |process| table(process).lock().free_from(first_new(process), process).next().is_some();
    Process::current().is_some_and(is_free)
}

pub fn is_directory(number: c_int) -> bool {
    on_file(number, |file| file.status().is_some_and(|status| status.is_directory())).unwrap_or(false)
}

pub fn is_epoll(number: c_int) -> Option<bool> {
    Some(matches!(own(number)?.kind, Kind::Epoll(_)))
}

/// Opened with `O_PATH`: it names a file for other calls, and nothing can be done with the file through it.
pub fn is_only_a_place(number: c_int) -> bool {
    on_file(number, |file| !file.access().may_read && !file.access().may_write).unwrap_or(false)
}

/// Both ends of a pipe have the same one, and so have all copies of a descriptor.
pub fn inode(number: c_int) -> Option<u64> {
    const PIPES: u64 = 1 << 32;
    const OTHERS: u64 = 1 << 33;
    let open = own(number)?;
    Some(match &open.kind {
        Kind::Pipe(pipe) => PIPES + pipe.index() as u64,
        Kind::BothEnds(ends) => PIPES + ends.index() as u64,
        _ => OTHERS + open.id,
    })
}

pub fn is_pipe(number: c_int) -> bool {
    own(number).is_some_and(|open| matches!(open.kind, Kind::Pipe(_) | Kind::BothEnds(_)))
}

pub fn change_epoll(epoll: c_int, operation: c_int, number: c_int, events: c_uint, data: c_ulong) -> c_int {
    const BAD_DESCRIPTOR: c_int = -9;
    const WRONG_ARGUMENT: c_int = -22;
    if index(number).is_none() {
        return BAD_DESCRIPTOR;
    }
    if is_only_a_place(number) {
        return BAD_DESCRIPTOR;
    }
    let change = |on: &Epoll| {
        if epoll == number { Err(WRONG_ARGUMENT) } else { on.change(operation, number, own(number), events, data) }
    };
    let refused = own(epoll).map_or(BAD_DESCRIPTOR, |_| WRONG_ARGUMENT);
    on_epoll(epoll, change).unwrap_or(Err(refused)).err().unwrap_or(0)
}

pub fn open_process(id: c_int) -> Option<c_int> {
    Process::find(id)?;
    add_own(Kind::Program(Program(id)), true, true)
}

pub fn add_graphics_buffer(buffer: Arc<render_node::Buffer>) -> Option<c_int> {
    add_own(Kind::Buffer(Buffer(buffer)), true, false)
}

pub fn graphics_buffer(number: c_int) -> Option<Arc<render_node::Buffer>> {
    match &own(number)?.kind {
        Kind::Buffer(buffer) => Some(buffer.0.clone()),
        _ => None,
    }
}

pub fn on_sound<T>(number: c_int, run: impl FnOnce(&Sound) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Sound(sound) => Some(run(sound)),
        _ => None,
    }
}

pub fn on_guests<T>(number: c_int, run: impl FnOnce(&guests::Handle) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Guests(handle) => Some(run(handle)),
        _ => None,
    }
}

pub fn add_guests(handle: guests::Handle) -> Option<c_int> {
    add_own(Kind::Guests(handle), true, true)
}

pub fn on_usb<T>(number: c_int, run: impl FnOnce(&usb::xhci::programs::Device) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Usb(device) => Some(run(device)),
        _ => None,
    }
}

pub fn on_camera<T>(number: c_int, run: impl FnOnce(&Handle) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Camera(camera) => Some(run(camera)),
        _ => None,
    }
}

pub fn on_pcm<T>(number: c_int, run: impl FnOnce(&Device) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Pcm(device) => Some(run(device)),
        _ => None,
    }
}

pub fn on_node<T>(number: c_int, run: impl FnOnce(&Node) -> T) -> Option<T> {
    match &own(number)?.kind {
        Kind::Node(node) => Some(run(node)),
        _ => None,
    }
}
