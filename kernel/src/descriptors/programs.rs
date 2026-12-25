use core::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};

use capi::export;
use capi::memory::{slice, slice_mut, text};

use super::channels::{Pipe, Terminal, Watches};
use super::epoll::Epoll;
use super::event::{Event, Timer};
use super::file::{MemoryFile, RegularFile, Seek, set_times};
use super::handles::{Buffer, Console, Node, Program};
use super::kinds::{Kind, NoCount, Outcome};
use super::*;
use crate::bindings::{app_t, drm_is_node_path, epoll_event};
use crate::files::{self, Path};
use crate::ipc::{named_pipe, terminal};
use crate::signals::Signal;
use crate::{memory_files, signals};

const O_WRONLY: c_int = 1;
const O_APPEND: c_int = 2;
const O_TRUNC: c_int = 4;
const O_CREAT: c_int = 8;
const O_CLOEXEC: c_int = 0x10;

const MOST_EVENTS: usize = 64;

const F_DUPFD: c_int = 0;
const F_GETFD: c_int = 1;
const F_SETFD: c_int = 2;
const F_DUPFD_CLOEXEC: c_int = 1030;

pub fn code(outcome: Outcome) -> c_long {
    outcome.map_or_else(Refusal::code, |len| len as c_long)
}

pub fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

pub fn number(number: Option<c_int>) -> c_int {
    number.unwrap_or(-1)
}

pub fn add_own(kind: Kind, waits: bool, ends_at_exec: bool) -> Option<c_int> {
    add(Process::current()?, Open::new(kind, waits), ends_at_exec)
}

fn terminal_number(path: &[u8]) -> Option<usize> {
    let digits = path.strip_prefix(b"/dev/pts/")?;
    digits.iter().all(u8::is_ascii_digit).then_some(())?;
    str::from_utf8(digits).ok()?.parse().ok()
}

fn open_file(path: &[u8], flags: c_int) -> Option<RegularFile> {
    let (may_write, appends) = (flags & O_WRONLY != 0, flags & O_APPEND != 0);
    let size = files::status(path, true).ok().map(|(status, _)| status.size);
    let size = match size {
        Some(size) if flags & O_TRUNC == 0 || !may_write => size,
        None if flags & O_CREAT == 0 => return None,
        _ => {
            files::write(path, &[]).ok()?;
            0
        }
    };
    Some(RegularFile::new(Path::new(&[path]).ok()?, if appends { size } else { 0 }, may_write, appends))
}

pub fn open(path: &CStr, flags: c_int) -> Option<c_int> {
    // SAFETY: the path is a C string.
    let is_node = unsafe { drm_is_node_path(path.as_ptr()) } != 0;
    let path = path.to_bytes();
    let kind = if is_node {
        Kind::Node(Node::open()?)
    } else if path == b"/dev/ptmx" {
        Kind::Terminal(Terminal::open()?)
    } else if path.starts_with(b"/dev/pts/") {
        Kind::Terminal(Terminal::open_program_side(terminal_number(path)?)?)
    } else {
        Kind::File(open_file(path, flags)?)
    };
    add_own(kind, true, flags & O_CLOEXEC != 0)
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

fn seek(number: c_int, offset: c_long, from: c_int) -> Option<c_long> {
    match &own(number)?.kind {
        Kind::File(file) => file.seek(offset, from),
        Kind::Memory(file) => file.seek(offset, from),
        _ => None,
    }
}

fn resize(number: c_int, size: c_long) -> Option<()> {
    let size = u64::try_from(size).ok()?;
    match &own(number)?.kind {
        Kind::File(file) => file.resize(size),
        Kind::Memory(file) => file.file().resize(size),
        _ => None,
    }
}

fn inner_number(number: c_int) -> Option<c_int> {
    match &own(number)?.kind {
        Kind::Terminal(terminal) => Some(terminal.number()),
        Kind::Node(node) => Some(node.number()),
        Kind::Memory(file) => Some(file.file().index()),
        _ => None,
    }
}

fn dup2(from: c_int, to: c_int) -> Option<c_int> {
    let process = Process::current()?;
    get(process, from)?;
    let place = index(to)?;
    if from == to { Some(to) } else { duplicate(process, from, place, false) }
}

pub fn control(number: c_int, command: c_int, argument: c_long) -> Option<c_int> {
    let process = Process::current()?;
    let open = get(process, number).or_else(|| {
        let is_console = (0..FIRST_NEW as c_int).contains(&number);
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
            let start = usize::try_from(argument).unwrap_or(0).max(FIRST_NEW);
            add_from(process, start, open, command == F_DUPFD_CLOEXEC)
        }
        _ => None,
    }
}

fn close_range(first: c_uint, last: c_uint, keeps_until_exec: bool) -> Option<()> {
    let process = Process::current()?;
    for number in first as c_int..=last.min(MOST as c_uint - 1) as c_int {
        if keeps_until_exec {
            change(process, number, |descriptor| descriptor.ends_at_exec = true);
        } else {
            close(process, number);
        }
    }
    Some(())
}

fn move_between_pipes(from: c_int, to: c_int, most: c_ulong, removes: bool) -> c_long {
    let moved =
        Process::current().and_then(|process| transfer::move_between_pipes(process, from, to, most as usize, removes));
    moved.map_or(-1, |len| len as c_long)
}

fn send_signal(number: c_int, signal: c_int) -> Option<()> {
    let process = program(number).filter(|process| !process.has_ended())?;
    signals::send(process, Signal::new(signal)?);
    Some(())
}

fn take_from(number: c_int, other: c_int) -> Option<c_int> {
    let process = program(number).filter(|process| !process.has_ended())?;
    add(Process::current()?, get(process, other)?, false)
}

fn open_shared(name: &[u8], creates: bool, is_new: bool) -> c_int {
    const TOO_MANY: c_int = -24;
    match memory_files::open(name, creates, is_new) {
        Ok(file) => add_own(Kind::Memory(MemoryFile::new(file)), true, false).unwrap_or(TOO_MANY),
        Err(error) => error,
    }
}

pub fn leads_elsewhere(process: Process, number: c_int) -> bool {
    get(process, number).is_some_and(|open| matches!(open.kind, Kind::Pipe(_) | Kind::File(_) | Kind::Memory(_)))
}

pub fn ready(process: Process, number: c_int, wanted: u32) -> u32 {
    const NOT_OPEN: u32 = 0x20;
    get(process, number).map_or(NOT_OPEN, |open| open.ready(process, wanted))
}

pub fn path_of(number: c_int) -> Option<Path> {
    on_file(number, |file| Path::new(&[file.path().to_bytes()]).ok()).flatten()
}

pub fn read_at(number: c_int, out: &mut [u8], offset: c_long) -> Option<c_long> {
    let offset = u64::try_from(offset).ok()?;
    on_file(number, |file| file.read_at(offset, out)).flatten().map(|len| len as c_long)
}

pub fn write_at(number: c_int, data: &[u8], offset: c_long) -> Option<c_long> {
    let (process, offset) = (Process::current()?, u64::try_from(offset).ok()?);
    on_file(number, |file| file.write_at(process, offset, data)).flatten().map(|len| len as c_long)
}

pub fn send_file(to: c_int, from: c_int, offset: Option<&mut u64>, most: usize) -> Option<c_long> {
    let process = Process::current().filter(|_| own(from).is_some() && own(to).is_some())?;
    Some(code(transfer::copy(process, to, from, offset, most)))
}

pub fn new_pipe(flags: c_int) -> Option<[c_int; 2]> {
    let ends = Pipe::pair()?.map(Kind::Pipe);
    add_pair(Process::current()?, ends, true, flags & O_CLOEXEC != 0)
}

pub fn open_named_pipe(path: &[u8], is_write_end: bool) -> Option<c_int> {
    add_own(Kind::Pipe(Pipe::open(named_pipe::find(path)?, is_write_end)), true, false)
}

pub fn new_memory_file(name: &[u8]) -> Option<c_int> {
    add_own(Kind::Memory(MemoryFile::new(memory_files::File::new(name)?)), true, false)
}

pub fn watch_path(number: c_int, path: &[u8], mask: u32) -> Option<c_int> {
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
    for number in 0..if is_linux { FIRST_NEW } else { 0 } {
        add_from(process, number, Open::new(Kind::Console(Console), true), false);
    }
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

pub fn fsync(number: c_int) -> c_long {
    status(on_file(number, |_| ())).into()
}

pub fn futimens(number: c_int, read: c_long, modified: c_long) -> c_long {
    status(on_file(number, |file| set_times(file.path().to_bytes(), read, modified)).flatten()).into()
}

pub fn pidfd_send_signal(number: c_int, signal: c_int) -> c_int {
    status(send_signal(number, signal))
}

pub fn pidfd_getfd(from: c_int, other: c_int) -> c_int {
    number(take_from(from, other))
}

pub fn splice(from: c_int, to: c_int, most: c_ulong) -> c_long {
    move_between_pipes(from, to, most, true)
}

pub fn tee(from: c_int, to: c_int, most: c_ulong) -> c_long {
    move_between_pipes(from, to, most, false)
}

export! {
    fn app_nfd_max() -> c_int { MOST as c_int }
    fn app_fd_is_open(number: c_int) -> c_int { own(number).is_some().into() }
    fn app_fd_type(number: c_int) -> c_int { own(number).map_or(-1, |open| open.kind.number()) }
    fn app_fd_obj(number: c_int) -> c_int { inner_number(number).unwrap_or(-1) }
    fn app_fd_close(number: c_int) -> c_int {
        status(Process::current().and_then(|process| close(process, number)))
    }
    fn app_fd_nonblock(number: c_int) -> c_int { own(number).is_some_and(|open| !open.waits()).into() }
    fn app_fd_set_nonblock(number: c_int, is_on: c_int) -> c_int {
        status(own(number).map(|open| open.waits.store(is_on == 0, Relaxed)))
    }
    fn app_fd_set_cloexec(number: c_int, is_on: c_int) -> c_int {
        let set = |process| change(process, number, |descriptor| descriptor.ends_at_exec = is_on != 0);
        status(Process::current().and_then(set))
    }
    fn app_fd_ready(program: *mut app_t, number: c_int, wanted: c_int) -> c_int {
        const NOT_OPEN: c_int = 0x20;
        let process = Process::of(program.cast());
        let ready = process.and_then(|process| Some(get(process, number)?.ready(process, wanted.cast_unsigned())));
        ready.map_or(NOT_OPEN, u32::cast_signed)
    }
    fn app_dup2(from: c_int, to: c_int) -> c_int { number(dup2(from, to)) }
    fn app_dup3(from: c_int, to: c_int, flags: c_int) -> c_int {
        let process = Process::current().filter(|_| from != to);
        number(process.and_then(|process| duplicate(process, from, index(to)?, flags & O_CLOEXEC != 0)))
    }
    fn app_fcntl(number: c_int, command: c_int, argument: c_long) -> c_long {
        control(number, command, argument).unwrap_or(-1).into()
    }
    fn app_close_range(first: c_uint, last: c_uint, flags: c_int) -> c_long {
        const UNTIL_EXEC: c_int = 4;
        if first > last { -2 } else { status(close_range(first, last, flags & UNTIL_EXEC != 0)).into() }
    }
    fn app_open_console_alias() -> c_int {
        let open = || Open::new(Kind::Console(Console), true);
        number(Process::current().and_then(|process| add_from(process, 0, open(), false)))
    }
    fn app_lseek(number: c_int, offset: c_long, from: c_int) -> c_long { seek(number, offset, from).unwrap_or(-1) }
    fn app_ftruncate(number: c_int, size: c_long) -> c_long { status(resize(number, size)).into() }
    fn app_memfd_size(number: c_int) -> c_long { on_memory(number, |file| file.file().info().size as c_long).unwrap_or(-1) }
    fn app_memfd_seal(number: c_int, more: u32) -> c_long {
        on_memory(number, |file| file.file().seal(more)).flatten().map_or(-1, c_long::from)
    }
    fn app_timerfd_create() -> c_int { number(add_own(Kind::Timer(Timer::new()), true, false)) }
    fn app_timerfd_settime(number: c_int, delay_ms: c_long, interval_ms: c_long) -> c_long {
        status(on_timer(number, |timer| timer.set(delay_ms, interval_ms))).into()
    }
    fn app_timerfd_remaining_ms(number: c_int) -> c_long {
        on_timer(number, |timer| timer.remaining_ms().unwrap_or(0) as c_long).unwrap_or(-1)
    }
    fn app_timerfd_interval_ms(number: c_int) -> c_long {
        on_timer(number, |timer| timer.interval_ms() as c_long).unwrap_or(0)
    }
    fn app_timerfd_set_realtime(number: c_int, is_on: c_int) {
        on_timer(number, |timer| timer.follow_the_clock(is_on != 0));
    }
    fn app_timerfd_is_realtime(number: c_int) -> c_int { on_timer(number, Timer::follows_the_clock).unwrap_or(false).into() }
    fn app_eventfd_create(value: c_uint, flags: c_int) -> c_int {
        const GIVES_ONE: c_int = 1;
        const ENDS_AT_EXEC: c_int = 2;
        const DOES_NOT_WAIT: c_int = 4;
        let event = Event::new(value, flags & GIVES_ONE != 0);
        number(add_own(Kind::Event(event), flags & DOES_NOT_WAIT == 0, flags & ENDS_AT_EXEC != 0))
    }
    fn app_inotify_init() -> c_int {
        number(Watches::new().and_then(|watches| add_own(Kind::Watches(watches), true, false)))
    }
    fn app_inotify_rm(number: c_int, id: c_int) -> c_int { status(on_watches(number, |watches| watches.remove(id)).flatten()) }
    fn app_epoll_create() -> c_int { number(add_own(Kind::Epoll(Epoll::new()), true, false)) }
    fn app_epoll_ctl(epoll: c_int, operation: c_int, number: c_int, events: c_uint, data: c_ulong) -> c_int {
        const BAD_DESCRIPTOR: c_int = -9;
        const WRONG_ARGUMENT: c_int = -22;
        if index(number).is_none() {
            return BAD_DESCRIPTOR;
        }
        let change = |on: &Epoll| {
            if epoll == number { Err(WRONG_ARGUMENT) } else { on.change(operation, number, own(number), events, data) }
        };
        on_epoll(epoll, change).unwrap_or(Err(BAD_DESCRIPTOR)).err().unwrap_or(0)
    }
    fn app_pidfd_open(id: c_int) -> c_int {
        let is_alive = Process::find(id).is_some_and(|process| !process.has_ended());
        number(is_alive.then(|| add_own(Kind::Program(Program(id)), true, false)).flatten())
    }
    fn app_pts_number(number: c_int) -> c_long {
        match own(number).as_deref() {
            Some(Open { kind: Kind::Terminal(terminal), .. }) if terminal.number() % 2 == 0 => (terminal.number() / 2).into(),
            _ => -1,
        }
    }
    fn app_drm_prime_fd(buffer: u32) -> c_int {
        number((buffer != 0).then(|| add_own(Kind::Buffer(Buffer(buffer)), true, false)).flatten())
    }
    fn app_drm_prime_handle_of(number: c_int) -> c_int {
        match own(number).as_deref() {
            Some(Open { kind: Kind::Buffer(Buffer(buffer)), .. }) => buffer.cast_signed(),
            _ => -1,
        }
    }
}

export! {
    unsafe fn app_open(path: *const c_char, flags: c_int) -> c_int { number(open(CStr::from_ptr(path), flags)) }
    unsafe fn app_fd_read(number: c_int, out: *mut c_void, most: c_ulong) -> c_long {
        code(transfer::read(number, slice_mut(out.cast(), most as usize)))
    }
    unsafe fn app_fd_write(number: c_int, data: *const c_void, len: c_ulong) -> c_long {
        code(transfer::write(number, slice(data.cast(), len as usize)))
    }
    unsafe fn app_pread(number: c_int, out: *mut c_void, most: c_ulong, offset: c_long) -> c_long { read_at(number, slice_mut(out.cast(), most as usize), offset).unwrap_or(-1) }
    unsafe fn app_fd_nread(number: c_int, out: *mut c_long) -> c_int {
        let unread = Process::current().and_then(|process| Some(get(process, number)?.kind.file().unread(process)));
        match unread {
            Some(Ok(len)) => {
                out.write(len as c_long);
                0
            }
            Some(Err(NoCount::NotConnected)) => -2,
            Some(Err(NoCount::NotKept)) | None => -1,
        }
    }
    unsafe fn descriptor_path(number: c_int, out: *mut c_char) -> *const c_char {
        let is_written = on_file(number, |file| {
            let path = file.path().to_bytes_with_nul();
            out.copy_from_nonoverlapping(path.as_ptr().cast(), path.len());
        });
        if is_written.is_some() { out } else { core::ptr::null() }
    }
    unsafe fn app_pipe2(out: *mut c_int, flags: c_int) -> c_int { status(new_pipe(flags).map(|numbers| out.cast::<[c_int; 2]>().write(numbers))) }
    unsafe fn app_memfd_create(name: *const c_char, _flags: c_int) -> c_int {
        number(new_memory_file(if name.is_null() { &[] } else { text(name) }))
    }
    unsafe fn app_shm_fd(name: *const c_char, creates: c_int, is_new: c_int) -> c_int {
        open_shared(if name.is_null() { &[] } else { text(name) }, creates != 0, is_new != 0)
    }
    unsafe fn app_inotify_add(number: c_int, path: *const c_char, mask: c_uint) -> c_int { watch_path(number, text(path), mask).unwrap_or(-1) }
    unsafe fn app_epoll_check(epoll: c_int, out: *mut epoll_event, most: c_int) -> c_int {
        let mut events = [epoll_event { events: 0, data: 0 }; MOST_EVENTS];
        let count = epoll_events(epoll, &mut events[..(most.max(0) as usize).min(MOST_EVENTS)]);
        out.copy_from_nonoverlapping(events.as_ptr(), count.max(0) as usize);
        count
    }
}
