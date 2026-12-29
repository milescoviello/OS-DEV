use draw::Surface;
use font::letters::{STRONG, USUAL};

use crate::icons::{MIDDLE, SMALL};
use crate::layout::Layout;
use crate::overlays::{Context, Switcher};
use crate::pages;
use crate::paint::{Area, LETTER, LINE, Paint, color};
use crate::system::System;
use crate::text::Line;
use crate::windows::{BUTTONS, Button, Content, Window};
use crate::{Desktop, picture_scale};

const SHADOW: i32 = 16;
const SHADOW_DROP: i32 = 5;

fn draw_client<S: System>(surface: &mut Surface, window: &Window<S::Program>, client: usize, system: &S) {
    let canvas = window.canvas();
    if !system.draw_client(client, &mut surface.part(canvas.into()), canvas.x, canvas.y) {
        surface.label(canvas.x + 14, canvas.y + 12, b"Starting...", color::DIM_TEXT);
    }
}

fn draw_program<S: System>(
    surface: &mut Surface,
    window: &Window<S::Program>,
    program: S::Program,
    is_focused: bool,
    system: &mut S,
) {
    let canvas = window.canvas();
    let Area { x, y, width, height } = canvas;
    if let Some(size) = system.picture_size(program) {
        system.set_room(program, [width, height]);
        if system.follows_window(program) {
            return system.draw_picture(program, &mut surface.part(canvas.into()), x, y, 1);
        }
        return system.draw_picture(program, surface, x, y, picture_scale(size));
    }
    system.set_text_size(program, [width / LETTER, height / LINE]);
    system.draw_text(program, surface, x, y, is_focused);
}

fn draw_button(surface: &mut Surface, area: Area, button: Button, color: u32) {
    let Area { x, y, .. } = area.in_the_middle_of([10, 10]);
    match button {
        Button::Hide => surface.bar(x, y + 5, 10, 1, color),
        Button::Fill => surface.rounded_outline(Area::new(x, y, 10, 10).into(), 2, color, 255),
        Button::Close => {
            for step in 0..10 {
                surface.bar(x + step, y + step, 1, 1, color);
                surface.bar(x + 9 - step, y + step, 1, 1, color);
            }
        }
    }
}

impl<S: System> Desktop<S> {
    pub fn title(&self, window: &Window<S::Program>) -> Line {
        match window.content {
            Content::Welcome => Line::new(b"Welcome"),
            Content::About => Line::new(b"About"),
            Content::Machine => Line::new(b"System Info"),
            Content::Files(_) => Line::new(b"Files"),
            Content::Program(program) => {
                let app = window.app.and_then(|opens| self.catalog.item(opens));
                app.map_or_else(|| self.system.title(program), |item| Line::new(item.name))
            }
            Content::Client(client) => self.system.client_title(client),
        }
    }

    fn draw_content(&mut self, surface: &mut Surface, index: usize, is_focused: bool) {
        let window = &self.windows.list()[index];
        let canvas = window.canvas();
        match &window.content {
            Content::Welcome => pages::draw_welcome(surface, canvas),
            Content::About => pages::draw_about(surface, canvas),
            Content::Machine => self.machine_page.draw(surface, canvas, &self.system),
            Content::Files(folder) => {
                self.files.draw(folder, canvas, surface, &mut self.system, self.catalog.icons());
            }
            Content::Program(program) => draw_program(surface, window, *program, is_focused, &mut self.system),
            Content::Client(client) => draw_client(surface, window, *client, &self.system),
        }
    }

    fn draw_title_bar(&self, surface: &mut Surface, index: usize, is_focused: bool) {
        const PRESSED: i32 = 7;
        let window = &self.windows.list()[index];
        let Area { x, y, .. } = window.area;
        let color = if is_focused { color::TEXT } else { color::DIM_TEXT };
        self.catalog.draw(surface, self.shown_for(window), [x + 12, y + 9], SMALL);
        let left = x + 12 + SMALL as i32 + 9;
        let width = window.button(Button::Hide).x - left - 8;
        surface.write_within([left, y + 10], width, self.title(window).get(), color, &STRONG);
        for button in BUTTONS {
            let area = window.button(button);
            let is_under_pointer = self.hover.is_button(index, button);
            match button {
                Button::Close if is_under_pointer => surface.tile(area, PRESSED, color::RED),
                _ if is_under_pointer => surface.highlight(area, PRESSED),
                _ => {}
            }
            draw_button(surface, area, button, color);
        }
    }

    fn draw_window(&mut self, surface: &mut Surface, index: usize) {
        const DARKNESS: [u32; 2] = [70, 130];
        const EDGES: [u32; 2] = [22, 42];
        let is_focused = self.windows.focused() == Some(index);
        let window = &self.windows.list()[index];
        let (area, radius) = (window.area, window.radius());
        if window.has_whole_screen {
            surface.fill(area.into(), 0);
            return self.draw_content(surface, index, is_focused);
        }
        let below = Area { y: area.y + SHADOW_DROP, ..area };
        surface.shadow(below.into(), radius, SHADOW - SHADOW_DROP, DARKNESS[usize::from(is_focused)]);
        let corners = surface.keep_corners(area.into(), radius);
        surface.fill(area.into(), color::WINDOW);
        self.draw_content(&mut surface.part(area.into()), index, is_focused);
        if !self.windows.list()[index].draws_own_frame {
            self.draw_title_bar(surface, index, is_focused);
        }
        surface.put_back_corners(&corners);
        surface.rounded_outline(area.into(), radius, color::LIGHT, EDGES[usize::from(is_focused)]);
    }

    fn draw_context(&self, surface: &mut Surface, context: &Context) {
        let rows: &[&str] = match context.window.map(|index| self.windows.list().get(index)) {
            None => &["Show Desktop", "Show All Windows", "Next Wallpaper"],
            Some(None) => return,
            Some(Some(window)) if window.restores_to.is_some() => {
                &["Restore", "Minimize", "Snap Left", "Snap Right", "Close"]
            }
            Some(Some(_)) => &["Maximize", "Minimize", "Snap Left", "Snap Right", "Close"],
        };
        surface.pane(context.area, 12);
        let pointer = self.system.pointer();
        let selected = context.row_at([pointer.x, pointer.y]);
        for (index, name) in rows.iter().enumerate() {
            let row = context.row(index);
            if selected == Some(index) {
                surface.highlight(row, 8);
            }
            surface.label(row.x + 10, row.y + 7, name.as_bytes(), color::TEXT);
        }
    }

    fn draw_switcher(&self, surface: &mut Surface, switcher: &Switcher) {
        const ROW: i32 = 40;
        const WIDTH: i32 = 400;
        const PADDING: i32 = 10;
        let windows = self.windows.list();
        let height = windows.len().max(1) as i32 * ROW + 2 * PADDING;
        let area = self.layout.room().in_the_middle_of([WIDTH, height]);
        surface.pane(area, 16);
        if windows.is_empty() {
            return surface.label(area.x + 24, area.y + 22, b"No windows here", color::DIM_TEXT);
        }
        for (index, window) in windows.iter().enumerate() {
            let y = area.y + PADDING + index as i32 * ROW;
            let row = Area::new(area.x + PADDING, y, area.width - 2 * PADDING, ROW);
            if index == switcher.selected {
                surface.tile(row, 10, color::SELECTED);
            }
            self.catalog.draw(surface, self.shown_for(window), [row.x + 10, row.y + 8], MIDDLE);
            let color = if window.is_hidden { color::DIM_TEXT } else { color::TEXT };
            surface.write_within([row.x + 46, row.y + 12], row.width - 56, self.title(window).get(), color, &USUAL);
        }
    }

    fn draw_overlays(&self, surface: &mut Surface) {
        if let Some(menu) = &self.overlays.menu {
            menu.draw(surface, &self.layout, &self.catalog);
        }
        if let Some(context) = &self.overlays.context {
            self.draw_context(surface, context);
        }
        if self.overlays.shows_help {
            pages::draw_help(surface, &self.layout);
        }
        if let Some(switcher) = &self.overlays.switcher {
            self.draw_switcher(surface, switcher);
        }
    }

    pub fn on_scene(&mut self, draw: impl FnOnce(&mut Self, &mut Surface)) {
        let mut scene = core::mem::take(&mut self.scene);
        let size = [self.layout.width, self.layout.height].map(|size| size as usize);
        if let Some(mut surface) = Surface::new(&mut scene, size, size[0]) {
            draw(self, &mut surface);
        }
        self.scene = scene;
    }

    pub fn draw_scene(&mut self) {
        let screen = self.layout.screen();
        self.on_scene(|desktop, surface| desktop.draw_part(surface, screen));
    }

    fn is_covered(&self, index: usize, part: Area) -> bool {
        let windows = self.windows.list();
        let seen = windows[index].area.grown(SHADOW).and(part);
        seen.is_empty() || windows[index + 1..].iter().any(|above| above.hides(seen))
    }

    pub fn has_whole_screen(&self) -> bool {
        self.windows.focused().is_some_and(|index| self.windows.list()[index].has_whole_screen)
    }

    pub fn draw_part(&mut self, surface: &mut Surface, part: Area) {
        let part = part.and(self.layout.screen());
        if part.is_empty() {
            return;
        }
        if !self.windows.list().iter().any(|window| window.hides(part)) {
            self.system.copy_wallpaper(surface, part.into());
        }
        let surface = &mut surface.part(part.into());
        for index in 0..self.windows.len() {
            if !self.windows.list()[index].is_hidden && !self.is_covered(index, part) {
                self.draw_window(surface, index);
            }
        }
        if let Some(half) = self.snaps_to {
            const INWARD: i32 = 6;
            let area = self.layout.half(half).grown(-INWARD).into();
            surface.rounded(area, 14, color::ACCENT, 50);
            surface.rounded_outline(area, 14, color::ACCENT, 200);
        }
        if !self.has_whole_screen() {
            if part.y < self.layout.bar().bottom() {
                self.draw_bar(surface);
            }
            if self.dock_is_shown() && part.bottom() > self.dock_area().y - 2 * Layout::DOCK_REACH {
                self.draw_dock(surface);
            }
        }
        self.draw_overlays(surface);
    }
}
