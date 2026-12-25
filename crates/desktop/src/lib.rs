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
use layout::{Half, Layout, TASKBAR};
use overlays::Overlays;
use pages::MachinePage;
use paint::{Area, color};
use pointer::Mouse;
use scene::draw_clock;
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
    needs_drawing: bool,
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
        self.meet_programs();
        let has_client_drawn = self.meet_clients();
        self.meet_pages();
        self.fit_pictures();
        self.read_key_events();
        self.read_keys();
        self.read_pointer();
        self.remove_ended_windows();
        self.show(has_client_drawn);
    }

    fn remove_ended_windows(&mut self) {
        let (system, before) = (&mut self.system, self.windows.len());
        self.windows.remove_everywhere(|window| match window.content {
            Content::Program(program) => !system.is_alive(program) && system.clean_up(program),
            Content::Client(index) => !system.client(index).is_some_and(|client| client.has_window),
            _ => false,
        });
        self.has_client_window = self.windows.everywhere().any(|window| window.client().is_some());
        if self.windows.len() < before {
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

    fn show(&mut self, has_client_drawn: bool) {
        let second = self.system.ms() / 1000;
        let is_new_second = self.second.replace(second) != Some(second);
        self.needs_drawing |= self.system.take_wallpaper_change();
        let has_moved = self.mouse.has_changed();
        self.needs_drawing |= has_moved && self.mouse.moves_window();
        let front = self.windows.front().and_then(Window::program);
        self.needs_drawing |= is_new_second && front.is_some_and(|program| self.system.has_caret(program));
        if self.needs_drawing {
            self.show_everything();
        } else if has_client_drawn {
            self.show_clients();
        }
        if !self.needs_drawing && is_new_second {
            self.show_clock(has_moved);
        } else if !self.needs_drawing && has_moved {
            self.show_cursor();
        }
        self.mouse.keep();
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

    fn show_clients(&mut self) {
        let start = self.system.cycles();
        self.on_scene(|desktop, surface| {
            for index in 0..desktop.windows.len() {
                let list = desktop.windows.list();
                let covers = |below: &Window<S::Program>| {
                    below.client().is_some() && !below.is_hidden && below.area.overlaps(list[index].area)
                };
                let is_drawn = list[index].client().is_some() || list[..index].iter().any(covers);
                if is_drawn && !list[index].is_hidden {
                    desktop.draw_window(surface, index);
                }
            }
        });
        let drawn = self.system.cycles();
        self.show_scene();
        self.statistics.add_part([drawn - start, self.system.cycles() - drawn], &self.system);
    }

    fn show_clock(&mut self, has_moved: bool) {
        let clock = self.layout.clock();
        let area = Area { y: self.layout.taskbar_top(), height: TASKBAR, ..clock };
        let [width, height] = S::CURSOR_SIZE;
        if area.overlaps(Area::new(self.cursor[0], self.cursor[1], width, height)) {
            self.draw_scene();
            return self.show_scene();
        }
        self.on_scene(|desktop, surface| draw_clock(surface, &desktop.layout, desktop.system.date()));
        self.copy_to_back(area);
        self.system.show_part(&self.back, area.into());
        if has_moved {
            self.show_cursor();
        }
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

    fn show_cursor(&mut self) {
        let [width, height] = S::CURSOR_SIZE;
        let area = |[x, y]: [i32; 2]| Area::new(x, y, width, height);
        let before = area(self.cursor);
        self.copy_to_back(before);
        self.draw_cursor();
        self.system.show_part(&self.back, before.into());
        self.system.show_part(&self.back, area(self.cursor).into());
    }
}
