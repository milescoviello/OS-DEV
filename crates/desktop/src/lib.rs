#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod arrivals;
mod files;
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

use alloc::boxed::Box;
use alloc::vec::Vec;

use draw::Surface;

use files::{Files, Folder};
use keyboard::Modifiers;
use layout::{Half, Layout};
use overlays::Overlays;
use pages::MachinePage;
use paint::{Area, color};
use pointer::Mouse;
use statistics::Statistics;
use system::System;
pub use text::{Line, Path, Text};
use windows::{Content, Window, Windows};

pub struct Desktop<S: System> {
    system: S,
    layout: Layout,
    scene: Vec<u32>,
    back: Vec<u32>,
    windows: Windows<S::Program>,
    opened: i32,
    files: Files,
    machine_page: MachinePage,
    overlays: Overlays,
    modifiers: Modifiers,
    mouse: Mouse,
    snaps_to: Option<Half>,
    cursor: [i32; 2],
    client_processes: Vec<i32>,
    has_client_window: bool,
    next_wallpaper: usize,
    next_screenshot: u32,
    second: Option<u64>,
    status: Line,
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
            layout: Layout { width, height, status_letters: 0 },
            status: Line::EMPTY,
            status_changes: 0,
            scene: wallpaper::filled(count, color::VOID)?,
            back: wallpaper::filled(count, color::VOID)?,
            windows: Windows::new(),
            opened: 0,
            files: Files::new(),
            machine_page: MachinePage::new(),
            overlays: Overlays::default(),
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
        desktop.open_first_windows();
        if !desktop.system.start("shell", None) {
            desktop.system.log(format_args!("[desktop] the shell did not start, so there is no window for it"));
        }
        desktop.draw_scene();
        desktop.show_scene();
        Some(desktop)
    }

    fn open_first_windows(&mut self) {
        let margin = self.layout.width / 24;
        let width = self.layout.width * 30 / 100;
        let height = self.layout.taskbar_top() - margin * 2;
        let welcome = Area::new(margin, margin, width, 316.min(height / 2));
        let y = welcome.bottom() + margin / 2;
        let files = Area::new(margin, y, width, height - welcome.height - margin / 2);
        self.windows.open(Window::new(welcome, Content::Welcome));
        self.windows.open(Window::new(files, Content::Files(Box::new(Folder::ROOT))));
    }

    pub fn step(&mut self) {
        self.needs_drawing = false;
        self.changed.clear();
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
        if let Some(chip) = self.layout.chip(index) {
            self.note_change(chip);
        }
    }

    fn remove_ended_windows(&mut self) {
        let (system, before) = (&mut self.system, self.windows.everywhere().count());
        self.windows.remove_everywhere(|window| match window.content {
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
            self.renew_status();
        }
        let has_moved = self.mouse.has_changed();
        self.needs_drawing |= has_moved && self.mouse.moves_window();
        if let Some(context) = self.overlays.context.as_ref().filter(|_| has_moved) {
            self.note_change(context.area);
        }
        let front = self.windows.front().and_then(Window::program);
        if is_new_second && front.is_some_and(|program| self.system.has_caret(program)) {
            self.note_window(self.windows.len() - 1);
        }
        if self.needs_drawing {
            self.show_everything();
        } else {
            if is_new_second {
                self.note_change(self.layout.clock());
            }
            if !self.changed.is_empty() || has_moved {
                self.show_changes();
            }
        }
        self.mouse.keep();
    }

    fn renew_status(&mut self) {
        let before = core::mem::replace(&mut self.status, self.system.status());
        if before.len() != self.status.len() {
            self.layout.status_letters = self.status.len() as i32;
            self.needs_drawing = true;
        } else if before != self.status
            && let Some(area) = self.layout.status()
        {
            self.note_change(area);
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
