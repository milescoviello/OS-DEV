#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod apps;
mod arrivals;
mod bar;
mod dock;
pub mod entry;
mod files;
mod hover;
mod icons;
mod keyboard;
mod keys;
mod layout;
mod menu;
mod overlays;
mod pages;
mod paint;
mod pointer;
mod scene;
mod statistics;
pub mod system;
#[cfg(test)]
mod tests;
mod text;
pub mod wallpaper;
mod windows;
pub mod zone;

use alloc::vec::Vec;

use draw::Surface;

pub use apps::Installed;
use apps::{Catalog, Opens};
use files::Files;
use hover::Hover;
pub use icons::Picture;
use keyboard::Modifiers;
use layout::{Half, Layout};
use overlays::Overlays;
use pages::MachinePage;
pub use paint::color as colors;
use paint::{Area, LINE, color};
use pointer::Mouse;
use statistics::Statistics;
use system::{Status, System};
pub use text::{Line, Path, Text};
use windows::{Content, Window, Windows};

pub struct Desktop<S: System> {
    system: S,
    layout: Layout,
    scene: Vec<u32>,
    back: Vec<u32>,
    windows: Windows<S::Program>,
    opened: i32,
    started: Option<Opens>,
    files: Files,
    machine_page: MachinePage,
    overlays: Overlays,
    catalog: Catalog,
    hover: Hover,
    reveals_dock: bool,
    modifiers: Modifiers,
    mouse: Mouse,
    snaps_to: Option<Half>,
    cursor: [i32; 2],
    client_processes: Vec<i32>,
    has_client_window: bool,
    next_wallpaper: usize,
    next_screenshot: u32,
    second: Option<u64>,
    clock: Line,
    status: Status,
    status_changes: u32,
    needs_drawing: bool,
    changed: Vec<Area>,
    statistics: Statistics,
}

fn picture_scale([width, height]: [i32; 2]) -> i32 {
    (700 / width.max(1)).min(520 / height.max(1)).max(1)
}

impl<S: System> Desktop<S> {
    pub fn new(size: [usize; 2], system: S) -> Option<Self> {
        let count = size[0].checked_mul(size[1])?;
        let [width, height] = size.map(|size| size as i32);
        let mut desktop = Self {
            system,
            layout: Layout { width, height },
            clock: Line::EMPTY,
            status: Status::default(),
            status_changes: 0,
            scene: wallpaper::filled(count, color::NIGHT)?,
            back: wallpaper::filled(count, color::NIGHT)?,
            windows: Windows::new(),
            opened: 0,
            started: None,
            files: Files::new(),
            machine_page: MachinePage::new(),
            overlays: Overlays::default(),
            catalog: Catalog::new(),
            hover: Hover::default(),
            reveals_dock: false,
            modifiers: Modifiers::default(),
            mouse: Mouse::default(),
            snaps_to: None,
            cursor: [0, 0],
            client_processes: Vec::new(),
            has_client_window: false,
            next_wallpaper: 0,
            next_screenshot: 0,
            second: None,
            needs_drawing: false,
            changed: Vec::new(),
            statistics: Statistics::default(),
        };
        if !desktop.system.start("shell", None) {
            desktop.system.log(format_args!("[desktop] the shell did not start, so there is no window for it"));
        }
        desktop.draw_scene();
        desktop.show_scene();
        Some(desktop)
    }

    fn meet_installed(&mut self) {
        if let Some((installed, picture)) = self.system.next_installed() {
            self.catalog.add(installed, picture);
            self.needs_drawing = true;
        }
    }

    pub fn step(&mut self) {
        self.needs_drawing = false;
        self.changed.clear();
        self.meet_installed();
        self.meet_programs();
        self.meet_clients();
        self.meet_pages();
        self.fit_pictures();
        self.read_key_events();
        self.read_keys();
        self.read_pointer();
        self.remove_ended_windows();
        self.show();
    }

    fn note_change(&mut self, area: Area) {
        if self.changed.try_reserve(1).is_ok() {
            self.changed.push(area);
        } else {
            self.needs_drawing = true;
        }
    }

    fn note_window(&mut self, index: usize) {
        let Some(window) = self.windows.list().get(index) else { return };
        if !window.is_hidden {
            self.note_change(window.area);
        }
    }

    pub(crate) fn note_program(&mut self, index: usize, program: S::Program) {
        if self.system.picture_size(program).is_some() {
            return self.note_window(index);
        }
        let Some([first, last]) = self.system.take_changed_rows(program) else { return };
        let window = &self.windows.list()[index];
        if !window.is_hidden {
            let canvas = window.canvas();
            let rows = Area { y: canvas.y + first * LINE, height: (last - first + 1) * LINE, ..window.area };
            self.note_change(rows.and(window.area));
        }
    }

    fn keep_failed_windows(&mut self) {
        const SOON_MS: u64 = 5000;
        let now = self.system.ms();
        for window in self.windows.everywhere_mut().filter(|window| !window.is_closing && !window.shows_failure) {
            let Some(program) = window.program().filter(|&program| !self.system.is_alive(program)) else { continue };
            window.shows_failure = now - window.opened_at < SOON_MS && self.system.explain_failure(program);
        }
    }

    fn remove_ended_windows(&mut self) {
        self.keep_failed_windows();
        let (system, before) = (&mut self.system, self.windows.everywhere().count());
        self.windows.remove_everywhere(|window| match window.content {
            Content::Program(_) if window.shows_failure && !window.is_closing => false,
            Content::Program(program) => !system.is_alive(program) && system.clean_up(program),
            Content::Client(index) => !system.client(index).is_some_and(|client| client.has_window),
            _ => false,
        });
        self.has_client_window = self.windows.everywhere().any(|window| window.client().is_some());
        if self.windows.everywhere().count() < before {
            self.mouse.release();
            self.overlays.context = None;
            self.needs_drawing = true;
        }
        for place in 0..S::MOST_PROGRAMS {
            let Some(program) = self.system.ended_program(place) else { continue };
            let has_window = self.windows.everywhere().any(|window| window.program() == Some(program));
            if !has_window && self.system.clean_up(program) {
                self.needs_drawing = true;
            }
        }
    }

    fn show(&mut self) {
        let second = self.system.ms() / 1000;
        let is_new_second = self.second.replace(second) != Some(second);
        self.needs_drawing |= self.system.take_wallpaper_change();
        let changes = self.system.status_changes();
        if core::mem::replace(&mut self.status_changes, changes) != changes || is_new_second {
            self.renew_bar();
        }
        let has_moved = self.mouse.has_changed();
        self.needs_drawing |= has_moved && self.mouse.moves_window();
        if let Some(context) = self.overlays.context.as_ref().filter(|_| has_moved) {
            self.note_change(context.area);
        }
        let front = self.windows.front().and_then(Window::program);
        if let Some(program) = front.filter(|&program| is_new_second && self.system.has_caret(program)) {
            self.note_program(self.windows.len() - 1, program);
        }
        if self.needs_drawing {
            self.show_everything();
        } else {
            if !self.changed.is_empty() || has_moved {
                self.show_changes();
            }
        }
        self.mouse.keep();
    }

    fn renew_bar(&mut self) {
        let (status, clock) = (self.system.status(), bar::date_and_time(self.system.date()));
        if core::mem::replace(&mut self.status, status) != status {
            self.note_change(self.layout.status());
        }
        if core::mem::replace(&mut self.clock, clock) != clock {
            self.note_change(self.layout.clock());
        }
    }

    fn show_everything(&mut self) {
        let selected = self.windows.len().saturating_sub(1);
        if let Some(switcher) = &mut self.overlays.switcher {
            switcher.selected = switcher.selected.min(selected);
        }
        let start = self.system.cycles();
        self.draw_scene();
        let drawn = self.system.cycles();
        self.show_scene();
        self.statistics.add_whole([drawn - start, self.system.cycles() - drawn], &self.system);
    }

    fn show_changes(&mut self) {
        let mut changed = core::mem::take(&mut self.changed);
        let start = self.system.cycles();
        self.on_scene(|desktop, surface| {
            for &area in &changed {
                desktop.draw_part(surface, area);
            }
        });
        let drawn = self.system.cycles();
        let [width, height] = S::CURSOR_SIZE;
        let cursor_area = |[x, y]: [i32; 2]| Area::new(x, y, width, height);
        let before = cursor_area(self.cursor);
        changed.iter().for_each(|&area| self.copy_to_back(area));
        self.copy_to_back(before);
        self.draw_cursor();
        let now = cursor_area(self.cursor);
        for area in changed.iter().copied().chain([before, now].into_iter().take(if before == now { 1 } else { 2 })) {
            self.system.show_part(&self.back, area.into());
        }
        if !changed.is_empty() {
            self.statistics.add_part([drawn - start, self.system.cycles() - drawn], &self.system);
        }
        changed.clear();
        self.changed = changed;
    }

    fn copy_to_back(&mut self, area: Area) {
        let size = [self.layout.width, self.layout.height].map(|size| size as usize);
        if let Some(mut back) = Surface::new(&mut self.back, size, size[0]) {
            back.copy_part(&self.scene, area.into());
        }
    }

    fn draw_cursor(&mut self) {
        let size = [self.layout.width, self.layout.height].map(|size| size as usize);
        let pointer = self.system.pointer();
        self.cursor = [pointer.x, pointer.y];
        if let Some(mut back) = Surface::new(&mut self.back, size, size[0]) {
            self.system.draw_cursor(&mut back, pointer.x, pointer.y);
        }
    }

    fn show_scene(&mut self) {
        self.back.copy_from_slice(&self.scene);
        self.draw_cursor();
        self.system.show(&self.back);
    }
}
