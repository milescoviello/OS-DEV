mod clipboard;
mod console;
mod reading;
mod settings;
mod show;

use core::ffi::{c_char, c_int};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use capi::export;
use capi::memory::bytes;
use terminal::editor::{Editor, History};
use terminal::keys::{self, Keys, PAGE_DOWN, PAGE_UP};
use terminal::{Terminal, USUAL_SIZE};

use crate::bindings::{app, app_current, app_slot_of, app_task};
use crate::lock::{Lock, TaskLock, with_interrupts};
use crate::{log, task};
use settings::Settings;

const MOST: usize = 32;
const LINES_PER_PAGE_KEY: usize = 4;

pub use clipboard::{MOST as MOST_IN_CLIPBOARD, read as read_clipboard, write as write_clipboard};
pub use show::watch_for_full_screen;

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
    has_changed: AtomicBool,
    is_announced: AtomicBool,
    is_out_of_memory: AtomicBool,
}

static WINDOWS: [Window; MOST] = [const { Window::new() }; MOST];

fn window(program: *mut app) -> Option<&'static Window> {
    // SAFETY: only compares the address with those of the process table.
    WINDOWS.get(usize::try_from(unsafe { app_slot_of(program) }).ok()?)
}

fn current() -> *mut app {
    // SAFETY: takes no arguments.
    unsafe { app_current() }
}

fn own_window() -> Option<&'static Window> {
    window(current())
}

impl Window {
    const fn new() -> Self {
        Self {
            terminal: TaskLock::new(Terminal::new()),
            line: TaskLock::new(Line { history: History::new(), editor: None }),
            input: Lock::new(Input { keys: Keys::new(), sequence: &[] }),
            settings: Lock::new(Settings::USUAL),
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

    fn write(&self, program: *mut app, text: &[u8]) {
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
            wake(program);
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

fn wake(program: *mut app) {
    // SAFETY: a process keeps its first task until it is taken off the table, and only then loses its window.
    unsafe {
        let waiting = app_task(program).cast::<task::Task>();
        if !waiting.is_null() {
            task::wake(waiting);
        }
    }
}

export! {
    fn app_cols() -> c_int { USUAL_SIZE.0 as c_int }
    fn app_rows() -> c_int { USUAL_SIZE.1 as c_int }
    fn app_sys_clear() {
        if let Some(window) = own_window() { window.change(Terminal::clear); }
    }
    fn app_setcolor(color: c_int) {
        if let Some(window) = own_window() { window.change(|terminal| terminal.set_color(color as u8)); }
    }
    fn app_set_caret(is_shown: c_int) {
        if let Some(window) = own_window() { window.change(|terminal| terminal.hide_caret(is_shown == 0)); }
    }
    fn app_grid_cols(program: *mut app) -> c_int {
        window(program).map_or(USUAL_SIZE.0, |window| window.look(|terminal| terminal.size().0)) as c_int
    }
    fn app_grid_rows(program: *mut app) -> c_int {
        window(program).map_or(USUAL_SIZE.1, |window| window.look(|terminal| terminal.size().1)) as c_int
    }
    fn app_set_grid(program: *mut app, columns: c_int, lines: c_int) {
        if let Some(window) = window(program) { window.change_if(|terminal| terminal.resize(columns, lines)); }
    }
    fn app_caret_hidden(program: *mut app) -> c_int {
        window(program).is_some_and(|window| window.look(Terminal::hides_caret)).into()
    }
    fn app_paste(program: *mut app) {
        if let Some(window) = window(program) {
            window.paste();
            wake(program);
        }
    }
    fn app_sel_begin(program: *mut app, row: c_int, column: c_int) {
        if let Some(window) = window(program) { window.change(|terminal| terminal.start_selection(row, column)); }
    }
    fn app_sel_extend(program: *mut app, row: c_int, column: c_int) {
        if let Some(window) = window(program) { window.change_if(|terminal| terminal.extend_selection(row, column)); }
    }
    fn app_sel_clear(program: *mut app) {
        if let Some(window) = window(program) { window.change_if(Terminal::end_selection); }
    }
    fn app_sel_commit(program: *mut app) {
        if let Some(window) = window(program) { window.copy_selection(); }
    }
    fn app_sel_word(program: *mut app, row: c_int, column: c_int) {
        if let Some(window) = window(program) && window.change(|terminal| terminal.select_word(row, column)) {
            window.copy_selection();
        }
    }
    fn app_scroll_frac(program: *mut app, part: c_int, of: c_int) {
        if let Some(window) = window(program) { window.change_if(|terminal| terminal.look_at_part(part, of)); }
    }
    fn window_reset(program: *mut app) {
        if let Some(window) = window(program) { window.reset(); }
    }
    fn window_clear(program: *mut app) {
        if let Some(window) = window(program) { window.change(Terminal::clear); }
    }
    fn window_take_change(program: *mut app) -> c_int {
        window(program).is_some_and(|window| window.has_changed.swap(false, Relaxed)).into()
    }
    fn window_take_color(program: *mut app, of: *mut app) {
        if let (Some(window), Some(of)) = (window(program), window(of)) {
            let color = of.look(Terminal::color);
            window.change(|terminal| terminal.set_color(color));
        }
    }
    fn window_keys(program: *mut app) -> c_int {
        window(program).map_or(0, |window| window.input.lock().keys.len()) as c_int
    }
    fn window_press(program: *mut app, key: c_char) {
        if let Some(window) = window(program) && window.press(key.cast_unsigned()) {
            wake(program);
        }
    }
}

export! {
    unsafe fn app_sys_write(text: *const c_char, len: u32) {
        if let Some(window) = own_window() { window.write(current(), bytes(text, len as c_int)); }
    }
    unsafe fn app_write_to(program: *mut app, text: *const c_char, len: u32) {
        if let Some(window) = window(program) {
            let text = bytes(text, len as c_int);
            show::report_output(program, &window.is_announced, text);
            window.write(program, text);
        }
    }
}
