use core::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use capi::export;
use capi::memory::slice;

use super::ring::Ring;
use crate::bindings::{app_killpg, app_sys_getpid};
use crate::lock::Lock;
use crate::task::Task;
use crate::wait::{Waiters, wait};
use crate::{log, timer};

const TERMINALS: usize = 8;
const ROOM: usize = 1023;

const RAISES_SIGNALS: u32 = 0x001;
const EDITS_LINES: u32 = 0x002;
const ECHOES: u32 = 0x008;
const MODES: u32 = RAISES_SIGNALS | EDITS_LINES | ECHOES;

const INTERRUPT: u8 = 3;
const END_OF_FILE: u8 = 4;
const BACKSPACE: u8 = 8;
const ERASE_LINE: u8 = 21;
const DELETE: u8 = 127;
const RUB_OUT: &[u8] = b"\x08 \x08";

const INTERRUPT_SIGNAL: c_int = 2;
const SIZE_SIGNAL: c_int = 28;

const SET_MODES: c_int = 0;
const SET_GROUP: c_int = 1;
const SET_SIZE: c_int = 2;
const GET_SIZE: c_int = 3;
const GET_MODES: c_int = 4;

static LOST: AtomicU64 = AtomicU64::new(0);

/// The program side reads `input` and writes `output`. The window side does the reverse.
struct Terminal {
    owner: c_int,
    window_ends: u32,
    is_window_open: bool,
    program_ends: u32,
    /// Stays open before the first program opens its side, or the window would read the end at once.
    is_program_open: bool,
    modes: u32,
    group: c_int,
    size: u32,
    is_at_end: bool,
    input: Ring<ROOM>,
    output: Ring<ROOM>,
    line: [u8; ROOM],
    line_len: usize,
    readers: Waiters,
    window_readers: Waiters,
}

static ALL: Lock<[Option<Terminal>; TERMINALS]> = Lock::new([const { None }; TERMINALS]);

impl Terminal {
    fn new(owner: c_int) -> Self {
        Self {
            owner,
            window_ends: 1,
            is_window_open: true,
            program_ends: 1,
            is_program_open: true,
            modes: MODES,
            group: owner,
            size: 0,
            is_at_end: false,
            input: Ring::new(),
            output: Ring::new(),
            line: [0; ROOM],
            line_len: 0,
            readers: Waiters::new(),
            window_readers: Waiters::new(),
        }
    }

    fn does(&self, mode: u32) -> bool {
        self.modes & mode != 0
    }

    fn echo(&mut self, bytes: &[u8]) {
        if self.does(ECHOES) {
            self.output.put(bytes);
            self.window_readers.wake();
        }
    }

    fn rub_out(&mut self) {
        if self.line_len > 0 {
            self.line_len -= 1;
            self.echo(RUB_OUT);
        }
    }

    fn finish_line(&mut self) {
        let len = core::mem::take(&mut self.line_len);
        let lost = len - self.input.put(&self.line[..len]);
        LOST.fetch_add(lost as u64, Relaxed);
        self.readers.wake();
    }

    fn type_byte(&mut self, byte: u8) -> Typed {
        if self.does(RAISES_SIGNALS) && byte == INTERRUPT {
            self.line_len = 0;
            self.echo(b"^C\n");
            return Typed::Signal(self.group, INTERRUPT_SIGNAL);
        }
        if !self.does(EDITS_LINES) {
            let is_taken = self.input.put(&[byte]) == 1;
            self.readers.wake();
            if is_taken {
                self.echo(&[byte]);
            }
            return if is_taken { Typed::Taken } else { Typed::Refused };
        }
        match byte {
            BACKSPACE | DELETE => self.rub_out(),
            ERASE_LINE => (0..self.line_len).for_each(|_| self.rub_out()),
            END_OF_FILE if self.line_len == 0 => {
                self.is_at_end = true;
                self.readers.wake();
            }
            END_OF_FILE => self.finish_line(),
            _ if self.line_len == ROOM => return Typed::Refused,
            _ => {
                self.echo(&[byte]);
                self.line[self.line_len] = byte;
                self.line_len += 1;
                if byte == b'\n' {
                    self.finish_line();
                }
            }
        }
        Typed::Taken
    }
}

enum Typed {
    Taken,
    Refused,
    Signal(c_int, c_int),
}

fn signal(group: c_int, number: c_int) {
    if group > 0 {
        // SAFETY: takes plain numbers, and no lock is held.
        unsafe { app_killpg(group, number) };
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
        terminal.readers.forget(task);
        terminal.window_readers.forget(task);
    }
}

fn open() -> Option<c_int> {
    // SAFETY: only reads which program runs this.
    let owner = unsafe { app_sys_getpid() };
    let mut all = ALL.lock();
    let slot = all.iter().position(Option::is_none)?;
    all[slot] = Some(Terminal::new(owner));
    Some(slot as c_int * 2)
}

fn write(number: c_int, bytes: &[u8]) -> c_long {
    report_first_output(bytes);
    if is_program_side(number) {
        return with(number, -1, |terminal, _| {
            let len = terminal.output.put(bytes);
            if len > 0 {
                terminal.window_readers.wake();
            }
            len as c_long
        });
    }
    if !with(number, false, |_, _| true) {
        return -1;
    }
    let lost = LOST.load(Relaxed);
    let mut done = 0;
    for &byte in bytes {
        match with(number, None, |terminal, _| Some(terminal.type_byte(byte))) {
            None | Some(Typed::Refused) => break,
            Some(Typed::Taken) => {}
            Some(Typed::Signal(group, number)) => signal(group, number),
        }
        done += 1;
    }
    report_loss(LOST.load(Relaxed) - lost);
    done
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
    unsafe extern "C" {
        static g_claude_exec_ms: AtomicU64;
        fn tui_watch(text: *const c_char, len: c_uint);
    }
    static IS_REPORTED: AtomicBool = AtomicBool::new(false);
    // SAFETY: C defines the counter, and `AtomicU64` has the layout of its `unsigned long`. The text is `bytes`.
    let started = unsafe {
        tui_watch(bytes.as_ptr().cast(), bytes.len() as c_uint);
        g_claude_exec_ms.load(Relaxed)
    };
    if started != 0 && !bytes.is_empty() && !IS_REPORTED.swap(true, Relaxed) {
        let now = timer::ms();
        log!(
            "[claude] FIRST OUTPUT at {now} ms since boot -- {} ms after launch (a floor for time-to-prompt; the \
             prompt itself is a pixel question)",
            now - started
        );
    }
}

/// # Safety
/// `out` has room for `most` bytes.
unsafe fn read(number: c_int, out: *mut u8, most: usize) -> c_long {
    wait(&ALL, |all| {
        let Some(terminal) = all.get_mut(slot(number)).and_then(Option::as_mut) else { return Some(-1) };
        let is_program = is_program_side(number);
        let has_peer = if is_program { terminal.is_window_open } else { terminal.is_program_open };
        let (ring, readers) = if is_program {
            (&mut terminal.input, &mut terminal.readers)
        } else {
            (&mut terminal.output, &mut terminal.window_readers)
        };
        readers.leave();
        if !ring.is_empty() {
            // SAFETY: passed on to the caller.
            return Some(unsafe { ring.take(out, most) } as c_long);
        }
        if is_program && core::mem::take(&mut terminal.is_at_end) || !has_peer {
            return Some(0);
        }
        readers.join();
        None
    })
}

fn close(number: c_int) -> bool {
    let mut all = ALL.lock();
    let Some(entry) = all.get_mut(slot(number)) else { return false };
    let Some(terminal) = entry else { return false };
    if is_program_side(number) {
        terminal.program_ends = terminal.program_ends.saturating_sub(1);
        terminal.is_program_open = terminal.program_ends > 0;
    } else {
        terminal.window_ends = terminal.window_ends.saturating_sub(1);
        terminal.is_window_open &= terminal.window_ends > 0;
    }
    terminal.readers.wake();
    terminal.window_readers.wake();
    if terminal.window_ends == 0 && terminal.program_ends == 0 {
        *entry = None;
    }
    true
}

fn control(number: c_int, command: c_int, value: c_int) -> c_int {
    let mut group = 0;
    let result = with(number, -1, |terminal, _| {
        match command {
            SET_MODES => terminal.modes = value.cast_unsigned() & MODES,
            SET_GROUP => terminal.group = value,
            SET_SIZE => {
                terminal.size = value.cast_unsigned();
                group = terminal.group;
            }
            GET_SIZE => return terminal.size.cast_signed(),
            GET_MODES => return terminal.modes.cast_signed(),
            _ => return -1,
        }
        0
    });
    signal(group, SIZE_SIGNAL);
    result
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

export! {
    fn pty_open() -> c_int { open().unwrap_or(-1) }
    fn pty_close(number: c_int) -> c_int { if close(number) { 0 } else { -1 } }
    fn pty_ref(number: c_int) -> c_int {
        with(number, -1, |terminal, is_program| {
            if is_program {
                terminal.program_ends += 1;
                terminal.is_program_open = true;
            } else {
                terminal.window_ends += 1;
            }
            0
        })
    }
    fn pty_disown(number: c_int) {
        with(number, (), |terminal, _| {
            terminal.owner = 0;
            terminal.program_ends = 0;
        });
    }
    fn pty_ctl(number: c_int, command: c_int, value: c_int) -> c_int { control(number, command, value) }
    fn pty_ready(number: c_int) -> c_int {
        with(number, false, |terminal, is_program| {
            if is_program {
                !terminal.input.is_empty() || terminal.is_at_end || !terminal.is_window_open
            } else {
                !terminal.output.is_empty() || !terminal.is_program_open
            }
        })
        .into()
    }
    fn pty_writable(number: c_int) -> c_int {
        with(number, true, |terminal, is_program| match (is_program, terminal.does(EDITS_LINES)) {
            (true, _) => terminal.output.room() > 0,
            (false, false) => terminal.input.room() > 0,
            (false, true) => terminal.line_len < ROOM,
        })
        .into()
    }
    fn pty_lost_bytes() -> c_ulong { LOST.load(Relaxed) }
    fn pty_nread(number: c_int) -> c_long {
        with(number, -1, |terminal, is_program| {
            (if is_program { terminal.input.len() } else { terminal.output.len() }) as c_long
        })
    }
    fn pty_pts_valid(terminal: c_int) -> c_int {
        (terminal >= 0 && with(terminal.saturating_mul(2), false, |terminal, _| terminal.is_window_open)).into()
    }
    fn pty_release_pid(owner: c_int) { close_all_of(owner) }
}

export! {
    unsafe fn pty_read(number: c_int, out: *mut c_void, most: c_ulong) -> c_long {
        read(number, out.cast(), most as usize)
    }
    unsafe fn pty_write(number: c_int, bytes: *const c_void, len: c_ulong) -> c_long {
        write(number, slice(bytes.cast(), len as usize))
    }
}
