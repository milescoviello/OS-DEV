mod clipboard;
pub mod console;
pub mod reading;
pub mod settings;
pub mod show;

use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use terminal::Terminal;
use terminal::editor::{Editor, History};
use terminal::keys::{self, DOWN, Keys, PAGE_DOWN, PAGE_UP, UP};
use terminal::mouse;

use crate::ipc::terminal::settings::Settings;
use crate::lock::{Lock, TaskLock, with_interrupts};
use crate::log;
use crate::processes::{MOST, Process};
use crate::signals::{self, SIZE_CHANGED};
use show::Found;

const LINES_PER_PAGE_KEY: usize = 4;

pub use clipboard::{MOST as MOST_IN_CLIPBOARD, read as read_clipboard, write as write_clipboard};
pub use reading::read;
pub use settings::wants_signals;
pub use show::{draw, has_caret, take_changed_rows, watch_for_full_screen};

struct Line {
    history: History,
    editor: Option<Editor>,
}

struct Input {
    keys: Keys,
    sequence: &'static [u8],
}

/// It belongs to a place in the process table and not to a process, because the window manager can still ask about a
/// process that just ended.
struct Window {
    terminal: TaskLock<Terminal>,
    line: TaskLock<Line>,
    input: Lock<Input>,
    settings: Lock<Settings>,
    found: Lock<Found>,
    has_changed: AtomicBool,
    is_announced: AtomicBool,
    is_out_of_memory: AtomicBool,
}

static WINDOWS: [Window; MOST] = [const { Window::new() }; MOST];

fn window_of(process: Process) -> &'static Window {
    &WINDOWS[process.slot()]
}

fn own_window() -> Option<&'static Window> {
    Process::current().map(window_of)
}

impl Window {
    const fn new() -> Self {
        Self {
            terminal: TaskLock::new(Terminal::new()),
            line: TaskLock::new(Line { history: History::new(), editor: None }),
            input: Lock::new(Input { keys: Keys::new(), sequence: &[] }),
            settings: Lock::new(Settings::USUAL),
            found: Lock::new(Found::NOTHING),
            has_changed: AtomicBool::new(false),
            is_announced: AtomicBool::new(false),
            is_out_of_memory: AtomicBool::new(false),
        }
    }

    fn look<T>(&self, look: impl FnOnce(&Terminal) -> T) -> T {
        with_interrupts(|| look(&self.terminal.lock()))
    }

    fn change<T>(&self, change: impl FnOnce(&mut Terminal) -> T) -> T {
        let result = with_interrupts(|| change(&mut self.terminal.lock()));
        self.has_changed.store(true, Relaxed);
        result
    }

    fn change_if(&self, change: impl FnOnce(&mut Terminal) -> bool) {
        if with_interrupts(|| change(&mut self.terminal.lock())) {
            self.has_changed.store(true, Relaxed);
        }
    }

    fn reset(&self) {
        self.change(|terminal| *terminal = Terminal::new());
        with_interrupts(|| *self.line.lock() = Line { history: History::new(), editor: None });
        *self.input.lock() = Input { keys: Keys::new(), sequence: &[] };
        *self.settings.lock() = Settings::USUAL;
        self.is_announced.store(false, Relaxed);
        self.is_out_of_memory.store(false, Relaxed);
    }

    fn write(&self, process: Process, text: &[u8]) {
        show::watch_for_full_screen(text);
        let mut has_answered = false;
        let written = self.change(|terminal| {
            terminal.write(text, &mut |answer| {
                let mut input = self.input.lock();
                answer.iter().for_each(|&byte| input.keys.push(byte));
                has_answered = true;
            })
        });
        if written.is_none() && !self.is_out_of_memory.swap(true, Relaxed) {
            log!("[tty] no memory for the screen of a program, so what it writes is lost");
        }
        if has_answered {
            process.wake();
        }
    }

    fn take_key(&self) -> Option<u8> {
        self.input.lock().keys.take()
    }

    fn press(&self, key: u8) -> bool {
        let is_for_history = self.look(|terminal| !terminal.hides_caret());
        match key {
            PAGE_UP if is_for_history => self.change_if(|terminal| terminal.look_further_back(LINES_PER_PAGE_KEY)),
            PAGE_DOWN if is_for_history => self.change_if(|terminal| terminal.look_less_back(LINES_PER_PAGE_KEY)),
            _ => {
                self.change_if(Terminal::look_at_newest);
                self.input.lock().keys.push(key);
                return true;
            }
        }
        false
    }

    fn paste(&self) {
        let is_marked = self.look(Terminal::marks_pastes);
        let mut text = [0; keys::MOST_PASTED];
        let len = clipboard::read(&mut text);
        self.input.lock().keys.paste(&text[..len], is_marked);
        self.change_if(Terminal::look_at_newest);
    }

    fn copy_selection(&self) {
        let mut text = [0; clipboard::MOST];
        match self.look(|terminal| terminal.selected_text(&mut text)) {
            Some(len) => clipboard::write(&text[..len]),
            None => self.change_if(Terminal::end_selection),
        }
    }
}

pub fn reset(process: Process) {
    window_of(process).reset();
}

pub fn clear(process: Process) {
    window_of(process).change(Terminal::clear);
}

pub fn take_change(process: Process) -> bool {
    window_of(process).has_changed.swap(false, Relaxed)
}

pub fn take_color(process: Process, of: Process) {
    let color = window_of(of).look(Terminal::color);
    window_of(process).change(|terminal| terminal.set_color(color));
}

pub fn press(process: Process, key: u8) {
    if window_of(process).press(key) {
        process.wake();
    }
}

pub fn clear_own() {
    if let Some(window) = own_window() {
        window.change(Terminal::clear);
    }
}

pub fn setcolor(color: c_int) {
    if let Some(window) = own_window() {
        window.change(|terminal| terminal.set_color(color as u8));
    }
}

pub fn set_caret(is_shown: c_int) {
    if let Some(window) = own_window() {
        window.change(|terminal| terminal.hide_caret(is_shown == 0));
    }
}

pub fn text_size(process: Process) -> [i32; 2] {
    let (columns, lines) = window_of(process).look(|terminal| terminal.size());
    [columns as i32, lines as i32]
}

pub fn set_text_size(process: Process, [columns, lines]: [i32; 2]) {
    let mut has_changed = false;
    window_of(process).change_if(|terminal| {
        has_changed = terminal.resize(columns, lines);
        has_changed
    });
    if has_changed {
        let is_shown_here = |other: &Process| *other == process || other.shown_in() == Some(process);
        Process::alive().filter(is_shown_here).for_each(|other| signals::send(other, SIZE_CHANGED));
    }
}

/// A program that wants the mouse gets the wheel too. One that covers the screen has nothing further back, so it gets the
/// keys that it would scroll with.
pub fn turn_wheel(process: Process, turns: i32, place: [i32; 2]) {
    const LINES: usize = 3;
    let window = window_of(process);
    let (is_up, count) = (turns > 0, turns.unsigned_abs() as usize);
    if window.look(Terminal::wants_mouse) {
        let button = if is_up { mouse::WHEEL_UP } else { mouse::WHEEL_DOWN };
        (0..count).for_each(|_| _ = report_mouse(process, button, place, true));
    } else if window.look(Terminal::has_covered_screen) {
        (0..count * LINES).for_each(|_| press(process, if is_up { UP } else { DOWN }));
    } else if is_up {
        window.change_if(|terminal| terminal.look_further_back(count * LINES));
    } else {
        window.change_if(|terminal| terminal.look_less_back(count * LINES));
    }
}

pub fn report_mouse(process: Process, button: u8, place: [i32; 2], is_pressed: bool) -> bool {
    let window = window_of(process);
    let Some(report) = window.look(|terminal| terminal.mouse_report(button, place, is_pressed)) else { return false };
    let mut input = window.input.lock();
    report.get().iter().for_each(|&byte| input.keys.push(byte));
    drop(input);
    process.wake();
    true
}

pub fn paste(process: Process) {
    window_of(process).paste();
    process.wake();
}

pub fn start_selection(process: Process, row: i32, column: i32) {
    window_of(process).change(|terminal| terminal.start_selection(row, column));
}

pub fn extend_selection(process: Process, row: i32, column: i32) {
    window_of(process).change_if(|terminal| terminal.extend_selection(row, column));
}

pub fn select_word(process: Process, row: i32, column: i32) {
    let window = window_of(process);
    if window.change(|terminal| terminal.select_word(row, column)) {
        window.copy_selection();
    }
}

pub fn copy_selection(process: Process) {
    window_of(process).copy_selection();
}

pub fn end_selection(process: Process) {
    window_of(process).change_if(Terminal::end_selection);
}

pub fn scroll_to(process: Process, part: i32, of: i32) {
    window_of(process).change_if(|terminal| terminal.look_at_part(part, of));
}

pub fn write(process: Process, text: &[u8]) {
    window_of(process).write(process, text);
}

pub fn write_to(process: Process, text: &[u8]) {
    let window = window_of(process);
    show::report_output(process, &window.is_announced, text);
    window.write(process, text);
}
