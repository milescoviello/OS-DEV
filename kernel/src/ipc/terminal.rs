pub mod settings;
mod typing;

use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use settings::{Patience, Settings};

use super::ring::Ring;
#[cfg(test)]
use super::tests::send_to_group;
use crate::descriptors::{FAILED, Refusal, Step};
use crate::linux_calls::execute::CLAUDE_STARTED_MS;
use crate::lock::Lock;
use crate::processes::Process;
use crate::processes::identity;
#[cfg(not(test))]
use crate::signals::send_to_group;
use crate::signals::{CONTINUE, HANG_UP, SIZE_CHANGED, Signal, send_or_end};
use crate::task::Task;
use crate::wait::{Wait, Waiters};
use crate::window::watch_for_full_screen;
use crate::{log, timer};

const TERMINALS: usize = 16;
const ROOM: usize = 1023;
const NO_GROUP: c_int = 0;

pub const SET_MODES: c_int = 0;
pub const SET_GROUP: c_int = 1;
pub const SET_SIZE: c_int = 2;
pub const GET_SIZE: c_int = 3;
pub const GET_MODES: c_int = 4;
pub const GET_GROUP: c_int = 5;

static LOST: AtomicU64 = AtomicU64::new(0);

/// The program side reads `input` and writes `output`. The window side does the reverse.
struct Terminal {
    owner: c_int,
    window_ends: u32,
    is_window_open: bool,
    program_ends: u32,
    /// Stays open before the first program opens its side, or the window would read the end at once.
    is_program_open: bool,
    follows_linux: bool,
    settings: Settings,
    takes_next: bool,
    holds_output: bool,
    gives_up_at: Option<u64>,
    group: c_int,
    size: u32,
    is_at_end: bool,
    input: Ring<ROOM>,
    output: Ring<ROOM>,
    line: [u8; ROOM],
    line_len: usize,
    readers: Waiters,
    writers: Waiters,
    window_readers: Waiters,
    window_writers: Waiters,
    belongs_to: Owner,
    marks_data: bool,
}

static ALL: Lock<[Option<Terminal>; TERMINALS]> = Lock::new([const { None }; TERMINALS]);

#[derive(Clone, Copy)]
pub struct Owner {
    pub user: u16,
    pub group: u16,
    pub permissions: u16,
}

impl Owner {
    /// Debian's number for the group `tty`, whose programs write messages to the terminals of others.
    const TERMINALS: u16 = 5;

    const fn new(user: u16) -> Self {
        Self { user, group: Self::TERMINALS, permissions: 0o620 }
    }
}

impl Terminal {
    fn new(owner: c_int, belongs_to: Owner) -> Self {
        Self {
            owner,
            belongs_to,
            marks_data: false,
            window_ends: 1,
            is_window_open: true,
            program_ends: 1,
            is_program_open: true,
            follows_linux: false,
            settings: Settings::OF_OWN_PROGRAMS,
            takes_next: false,
            holds_output: false,
            gives_up_at: None,
            group: owner,
            size: 0,
            is_at_end: false,
            input: Ring::new(),
            output: Ring::new(),
            line: [0; ROOM],
            line_len: 0,
            readers: Waiters::new(),
            writers: Waiters::new(),
            window_readers: Waiters::new(),
            window_writers: Waiters::new(),
        }
    }

    fn all_waiters(&mut self) -> [&mut Waiters; 4] {
        [&mut self.readers, &mut self.writers, &mut self.window_readers, &mut self.window_writers]
    }

    fn change_settings(&mut self, settings: Settings) {
        let read_lines = self.settings.reads_lines();
        self.settings = settings;
        self.takes_next = false;
        self.gives_up_at = None;
        if self.follows_linux && read_lines && !settings.reads_lines() && self.line_len > 0 {
            self.finish_line();
        }
    }

    fn read_typed(&mut self, out: &mut [u8], wait: Wait) -> Step {
        const LOOK_AGAIN_MS: u64 = 10;
        self.readers.leave();
        let Patience { least, most_ms } = self.settings.patience();
        let has_enough = self.input.len() >= least.min(out.len()) || most_ms > 0;
        if !self.input.is_empty() && has_enough {
            self.gives_up_at = None;
            self.window_writers.wake();
            let is_line = self.follows_linux && self.settings.reads_lines();
            return Step::Done(Ok(if is_line { self.input.take_line(out) } else { self.input.take(out) }));
        }
        if core::mem::take(&mut self.is_at_end) || !self.is_window_open || out.is_empty() {
            return Step::Done(Ok(0));
        }
        if least == 0 {
            let now = timer::ms();
            let end = *self.gives_up_at.get_or_insert(now + most_ms);
            if now >= end {
                self.gives_up_at = None;
                return Step::Done(Ok(0));
            }
            return Step::LookAgain { after_ms: LOOK_AGAIN_MS.min(end - now) };
        }
        self.readers.join_if(wait);
        Step::Blocked { moved: 0 }
    }

    fn take_shown(&mut self, out: &mut [u8]) -> usize {
        const DATA: u8 = 0;
        if !self.marks_data {
            return self.output.take(out);
        }
        let Some((mark, rest)) = out.split_first_mut() else { return 0 };
        *mark = DATA;
        1 + self.output.take(rest)
    }

    fn read_shown(&mut self, out: &mut [u8], wait: Wait) -> Step {
        self.window_readers.leave();
        if !self.output.is_empty() && !self.holds_output {
            self.writers.wake();
            return Step::Done(Ok(self.take_shown(out)));
        }
        if !self.is_program_open {
            return Step::Done(Ok(0));
        }
        self.window_readers.join_if(wait);
        Step::Blocked { moved: 0 }
    }

    fn write_shown(&mut self, bytes: &[u8], wait: Wait) -> Step {
        self.writers.leave();
        if !self.is_window_open {
            return Step::Done(Err(Refusal::HungUp));
        }
        let moved = self.print(bytes);
        if moved > 0 {
            self.window_readers.wake();
        }
        if moved == bytes.len() {
            return Step::Done(Ok(moved));
        }
        self.writers.join_if(wait);
        Step::Blocked { moved }
    }
}

enum Typed {
    Taken,
    Refused,
    Signal(c_int, Signal),
}

fn signal(group: c_int, signal: Signal) {
    if group > 0 {
        send_to_group(group, signal);
    }
}

fn slot(number: c_int) -> usize {
    usize::try_from(number).map_or(TERMINALS, |number| number / 2)
}

/// Programs hold twice the terminal's number, plus one on the program side.
fn is_program_side(number: c_int) -> bool {
    number & 1 != 0
}

fn with<T>(number: c_int, or: T, work: impl FnOnce(&mut Terminal, bool) -> T) -> T {
    let mut all = ALL.lock();
    let terminal = all.get_mut(slot(number)).and_then(Option::as_mut);
    terminal.map_or(or, |terminal| work(terminal, is_program_side(number)))
}

pub fn forget(task: *mut Task) {
    for terminal in ALL.lock().iter_mut().flatten() {
        terminal.all_waiters().into_iter().for_each(|waiters| waiters.forget(task));
    }
}

pub fn open() -> Option<c_int> {
    let (owner, user) =
        Process::current().map_or((0, 0), |process| (process.id(), identity::of(process).user.effective as u16));
    let mut all = ALL.lock();
    let slot = all.iter().position(Option::is_none)?;
    all[slot] = Some(Terminal::new(owner, Owner::new(user)));
    Some(slot as c_int * 2)
}

pub fn owner_of(index: usize) -> Owner {
    let all = ALL.lock();
    all.get(index).and_then(Option::as_ref).map_or(Owner::new(0), |terminal| terminal.belongs_to)
}

pub fn change_owner(index: usize, change: impl FnOnce(&mut Owner)) {
    if let Some(terminal) = ALL.lock().get_mut(index).and_then(Option::as_mut) {
        change(&mut terminal.belongs_to);
    }
}

pub fn open_as_linux() -> Option<c_int> {
    let number = open()?;
    with(number, (), |terminal, _| {
        (terminal.follows_linux, terminal.settings, terminal.group) = (true, Settings::USUAL, NO_GROUP);
    });
    Some(number)
}

pub fn write(number: c_int, bytes: &[u8]) -> Option<usize> {
    report_first_output(bytes);
    if is_program_side(number) {
        return with(number, None, |terminal, _| {
            let len = terminal.print(bytes);
            if len > 0 {
                terminal.window_readers.wake();
            }
            Some(len)
        });
    }
    with(number, None, |_, _| Some(()))?;
    let lost = LOST.load(Relaxed);
    let mut done = 0;
    for &byte in bytes {
        match with(number, None, |terminal, _| Some(terminal.type_byte(byte))) {
            None | Some(Typed::Refused) => break,
            Some(Typed::Taken) => {}
            Some(Typed::Signal(group, raised)) => signal(group, raised),
        }
        done += 1;
    }
    report_loss(LOST.load(Relaxed) - lost);
    Some(done)
}

pub fn hear(number: c_int, writes: bool, joins: bool) {
    with(number, (), |terminal, _| {
        let [readers, writers, window_readers, window_writers] = terminal.all_waiters();
        let (readers, writers) =
            if is_program_side(number) { (readers, writers) } else { (window_readers, window_writers) };
        readers.hear(joins);
        writers.hear(joins && writes);
    });
}

pub fn times_changed(number: c_int) -> u32 {
    with(number, 0, |terminal, _| {
        let [readers, writers, window_readers, window_writers] = terminal.all_waiters();
        let (readers, writers) =
            if is_program_side(number) { (readers, writers) } else { (window_readers, window_writers) };
        readers.times_woken().wrapping_add(writers.times_woken())
    })
}

pub fn write_all(number: c_int, bytes: &[u8], wait: Wait) -> Step {
    if is_program_side(number) {
        report_first_output(bytes);
        return with(number, FAILED, |terminal, _| terminal.write_shown(bytes, wait));
    }
    with(number, (), |terminal, _| terminal.window_writers.join_if(wait));
    let Some(moved) = write(number, bytes) else { return FAILED };
    if moved < bytes.len() {
        return Step::Blocked { moved };
    }
    with(number, (), |terminal, _| terminal.window_writers.leave());
    Step::Done(Ok(moved))
}

fn report_loss(lost: u64) {
    static REPORTS: AtomicU64 = AtomicU64::new(0);
    if lost > 0 && REPORTS.fetch_add(1, Relaxed) < 4 {
        log!(
            "[pty] LOST {lost} byte(s) of a committed line: the slave's input ring is full. The program on the other \
             end has not read for a while and its input is now incomplete."
        );
    }
}

fn report_first_output(bytes: &[u8]) {
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    watch_for_full_screen(bytes);
    let started = CLAUDE_STARTED_MS.load(Relaxed);
    if started != 0 && !bytes.is_empty() && !IS_REPORTED.swap(true, Relaxed) {
        let now = timer::ms();
        log!(
            "[claude] FIRST OUTPUT at {now} ms since boot -- {} ms after launch (a floor for time-to-prompt; the \
             prompt itself is a pixel question)",
            now - started
        );
    }
}

pub fn read(number: c_int, out: &mut [u8], wait: Wait) -> Step {
    with(
        number,
        FAILED,
        |terminal, is_program| {
            if is_program { terminal.read_typed(out, wait) } else { terminal.read_shown(out, wait) }
        },
    )
}

/// The programs of a terminal that is gone would wait for it forever.
fn hang_up(slot: usize, group: c_int) {
    signal(group, HANG_UP);
    signal(group, CONTINUE);
    for process in Process::alive().filter(|process| process.terminal() == Some(slot)) {
        let is_leader = process.session() == process.id();
        process.leave_terminal();
        if is_leader && process.group() != group {
            send_or_end(process, HANG_UP);
            send_or_end(process, CONTINUE);
        }
    }
}

pub fn close(number: c_int) -> bool {
    let Some(left) = close_side(number) else { return false };
    if let Some(group) = left {
        hang_up(slot(number), group);
    }
    true
}

fn close_side(number: c_int) -> Option<Option<c_int>> {
    let mut all = ALL.lock();
    let entry = all.get_mut(slot(number))?;
    let terminal = entry.as_mut()?;
    let was_open = terminal.is_window_open;
    if is_program_side(number) {
        terminal.program_ends = terminal.program_ends.saturating_sub(1);
        terminal.is_program_open = terminal.program_ends > 0;
    } else {
        terminal.window_ends = terminal.window_ends.saturating_sub(1);
        terminal.is_window_open &= terminal.window_ends > 0;
    }
    terminal.all_waiters().into_iter().for_each(Waiters::wake);
    let left = (terminal.follows_linux && was_open && !terminal.is_window_open).then_some(terminal.group);
    if terminal.window_ends == 0 && terminal.program_ends == 0 {
        *entry = None;
    }
    Some(left)
}

pub fn control(number: c_int, command: c_int, value: c_int) -> c_int {
    let mut group = 0;
    let result = with(number, -1, |terminal, _| {
        match command {
            SET_MODES => {
                let mut settings = terminal.settings;
                settings.set_modes(value.cast_unsigned());
                terminal.change_settings(settings);
            }
            SET_GROUP => terminal.group = value,
            SET_SIZE => {
                terminal.size = value.cast_unsigned();
                group = terminal.group;
            }
            GET_SIZE => return terminal.size.cast_signed(),
            GET_MODES => return terminal.settings.modes().cast_signed(),
            GET_GROUP => return terminal.group,
            _ => return -1,
        }
        0
    });
    signal(group, SIZE_CHANGED);
    result
}

pub fn mark_data(number: c_int, marks: bool) {
    with(number, (), |terminal, _| terminal.marks_data = marks);
}

pub fn settings_of(number: c_int) -> Option<Settings> {
    with(number, None, |terminal, _| Some(terminal.settings))
}

pub fn change_settings(number: c_int, settings: Settings, forgets_typed: bool) {
    with(number, (), |terminal, _| {
        if forgets_typed {
            terminal.forget_typed();
        }
        terminal.change_settings(settings);
    });
}

pub fn forget_typed(number: c_int) {
    with(number, (), |terminal, _| terminal.forget_typed());
}

pub fn forget_shown(number: c_int) {
    with(number, (), |terminal, _| {
        terminal.output.clear();
        terminal.writers.wake();
    });
}

pub fn is_behind(process: Process, number: c_int, writes: bool) -> bool {
    process.terminal() == Some(slot(number))
        && with(number, false, |terminal, is_program| {
            is_program
                && terminal.follows_linux
                && terminal.group > 0
                && terminal.group != process.group()
                && (!writes || terminal.settings.stops_writers_behind())
        })
}

pub fn open_program_side(terminal: usize) -> Option<c_int> {
    let number = c_int::try_from(terminal.checked_mul(2)?).ok()? + 1;
    with(number, None, |terminal, _| {
        terminal.is_window_open.then(|| {
            terminal.program_ends += 1;
            terminal.is_program_open = true;
            number
        })
    })
}

pub fn exists(terminal: usize) -> bool {
    ALL.lock().get(terminal).is_some_and(Option::is_some)
}

/// Otherwise the terminal would end with the program that opened it, while others still use it.
pub fn give_away(number: c_int) {
    with(number, (), |terminal, _| {
        terminal.owner = 0;
        terminal.program_ends = 0;
    });
}

pub fn can_read(number: c_int) -> bool {
    with(number, false, |terminal, is_program| {
        if is_program {
            let Patience { least, most_ms } = terminal.settings.patience();
            let least = if most_ms > 0 { 1 } else { least.max(1) };
            terminal.input.len() >= least || terminal.is_at_end || !terminal.is_window_open
        } else {
            !terminal.output.is_empty() && !terminal.holds_output || !terminal.is_program_open
        }
    })
}

pub fn is_other_side_open(number: c_int) -> bool {
    with(
        number,
        true,
        |terminal, is_program| {
            if is_program { terminal.is_window_open } else { terminal.is_program_open }
        },
    )
}

pub fn can_write(number: c_int) -> bool {
    with(number, true, |terminal, is_program| match (is_program, terminal.settings.reads_lines()) {
        (true, _) if terminal.follows_linux => terminal.output.room() > 1 || !terminal.is_window_open,
        (true, _) => terminal.output.room() > 0,
        (false, false) => terminal.input.room() > 0,
        (false, true) => terminal.follows_linux || terminal.line_len < ROOM,
    })
}

pub fn unread(number: c_int) -> Option<usize> {
    with(number, None, |terminal, is_program| {
        Some(if is_program { terminal.input.len() } else { terminal.output.len() })
    })
}

fn close_all_of(owner: c_int) {
    for slot in 0..TERMINALS as c_int {
        let is_own = with(slot * 2, false, |terminal, _| {
            let is_own = terminal.owner == owner;
            if is_own {
                terminal.owner = 0;
            }
            is_own
        });
        if is_own {
            close(slot * 2);
            close(slot * 2 + 1);
        }
    }
}

pub fn release_of(owner: c_int) {
    close_all_of(owner)
}
