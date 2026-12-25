use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ffi::{c_int, c_long};
use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

use draw::Surface;

use super::{MOST, Process};
use crate::lock::{Lock, TaskLock};
use crate::signals::{self, INTERRUPT};
use crate::{user, window};

const MOST_COLUMNS: c_int = 1024;
const MOST_ROWS: c_int = 768;
const MOST_KEYS: usize = 63;

struct Picture {
    pixels: Vec<u32>,
    columns: usize,
    rows: usize,
}

#[derive(Clone, Copy, Default)]
struct Mouse {
    x: c_int,
    y: c_int,
    buttons: c_int,
    moved: (c_int, c_int),
}

struct Screen {
    picture: TaskLock<Picture>,
    has_changed: AtomicBool,
    wants_raw_keys: AtomicBool,
    raw_keys: Lock<VecDeque<u16>>,
    mouse: Lock<Mouse>,
}

static SCREENS: [Screen; MOST] = [const { Screen::new() }; MOST];

fn screen(process: Process) -> &'static Screen {
    &SCREENS[process.slot()]
}

fn own() -> Option<&'static Screen> {
    Process::current().map(screen)
}

impl Picture {
    const NONE: Self = Self { pixels: Vec::new(), columns: 0, rows: 0 };

    fn resize(&mut self, columns: usize, rows: usize) -> Option<()> {
        if (self.columns, self.rows) != (columns, rows) {
            *self = Self::NONE;
            self.pixels.try_reserve_exact(columns * rows).ok()?;
            self.pixels.resize(columns * rows, 0);
            (self.columns, self.rows) = (columns, rows);
        }
        self.pixels.fill(0);
        Some(())
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: every byte of a pixel is a plain number.
        unsafe { self.pixels.align_to_mut::<u8>() }.1
    }
}

impl Screen {
    const fn new() -> Self {
        Self {
            picture: TaskLock::new(Picture::NONE),
            has_changed: AtomicBool::new(false),
            wants_raw_keys: AtomicBool::new(false),
            raw_keys: Lock::new(VecDeque::new()),
            mouse: Lock::new(Mouse { x: 0, y: 0, buttons: 0, moved: (0, 0) }),
        }
    }

    fn start_picture(&self, columns: c_int, rows: c_int) -> Option<()> {
        let is_right = (1..=MOST_COLUMNS).contains(&columns) && (1..=MOST_ROWS).contains(&rows);
        is_right.then_some(())?;
        self.picture.lock().resize(columns as usize, rows as usize)?;
        self.has_changed.store(true, Relaxed);
        Some(())
    }

    fn show(&self, address: u64) -> Option<()> {
        let mut picture = self.picture.lock();
        (picture.columns > 0 && user::read(address, picture.bytes())).then_some(())?;
        self.has_changed.store(true, Relaxed);
        Some(())
    }
}

pub fn show(process: Process, pixels: u64) -> Option<()> {
    super::end_if_killed();
    screen(process).show(pixels)
}

pub fn has_picture(process: Process) -> bool {
    screen(process).picture.lock().columns > 0
}

pub fn forget(process: Process) {
    let screen = screen(process);
    let before = core::mem::replace(&mut *screen.picture.lock(), Picture::NONE);
    drop(before);
    screen.has_changed.store(false, Relaxed);
    screen.wants_raw_keys.store(false, Relaxed);
    screen.raw_keys.lock().clear();
    *screen.mouse.lock() = Mouse::default();
}

/// Ctrl+C is a signal for programs that take it as one, and a key for the others.
pub fn press(process: Process, key: u8) {
    const CONTROL_C: u8 = 0x83;
    const END_OF_TEXT: u8 = 3;
    if key != CONTROL_C {
        return window::press(process, key);
    }
    if !window::wants_signals(process) {
        window::press(process, END_OF_TEXT);
    } else if let Some(group) = signals::foreground() {
        signals::send_to_group(group, INTERRUPT);
    } else if signals::has_action(process, INTERRUPT) {
        signals::send(process, INTERRUPT);
    } else {
        window::press(process, key);
    }
}

fn status(done: Option<()>) -> c_int {
    if done.is_some() { 0 } else { -1 }
}

pub fn gfx_init(columns: c_int, rows: c_int) -> c_int {
    status(own().and_then(|screen| screen.start_picture(columns, rows)))
}

pub fn set_rawkb(is_on: c_int) {
    if let Some(screen) = own() {
        screen.wants_raw_keys.store(is_on != 0, Relaxed);
    }
}

pub fn next_key_event() -> c_int {
    own().and_then(|screen| screen.raw_keys.lock().pop_front()).map_or(-1, c_int::from)
}

pub fn get_mouse() -> c_long {
    let Mouse { x, y, buttons, .. } = own().map_or(Mouse::default(), |screen| *screen.mouse.lock());
    c_long::from(buttons & 7) << 32 | c_long::from(y & 0xFFFF) << 16 | c_long::from(x & 0xFFFF)
}

pub fn get_mouse_rel() -> c_long {
    let (right, down) = own().map_or((0, 0), |screen| core::mem::take(&mut screen.mouse.lock().moved));
    c_long::from(down) << 32 | c_long::from(right.cast_unsigned())
}

pub fn take_change(process: Process) -> bool {
    let has_changed = screen(process).has_changed.swap(false, Relaxed);
    window::take_change(process) || has_changed
}

pub fn wants_key_events(process: Process) -> bool {
    screen(process).wants_raw_keys.load(Relaxed)
}

pub fn send_key_event(process: Process, event: u16) {
    let mut keys = screen(process).raw_keys.lock();
    if keys.len() < MOST_KEYS {
        keys.push_back(event);
    }
}

pub fn point(process: Process, place: Option<[i32; 2]>, buttons: u32) {
    const OUTSIDE: [i32; 2] = [-1, -1];
    let [x, y] = place.unwrap_or(OUTSIDE);
    let mut mouse = screen(process).mouse.lock();
    *mouse = Mouse { x, y, buttons: buttons.cast_signed(), ..*mouse };
}

pub fn move_pointer(process: Process, [right, down]: [i32; 2]) {
    let moved = &mut screen(process).mouse.lock().moved;
    *moved = (moved.0.wrapping_add(right), moved.1.wrapping_add(down));
}

pub fn picture_size(process: Process) -> Option<[i32; 2]> {
    let picture = screen(process).picture.lock();
    (picture.columns > 0).then_some([picture.columns as i32, picture.rows as i32])
}

pub fn draw_picture(process: Process, surface: &mut Surface, x: i32, y: i32, scale: i32) {
    let picture = screen(process).picture.lock();
    surface.copy_picture(x, y, &picture.pixels, [picture.columns, picture.rows], scale.max(0) as usize);
}
