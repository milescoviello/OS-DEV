use draw::{Rect, Surface};

use crate::icons;
use crate::layout::{Layout, TASKBAR, WORKSPACE_WIDTH};
use crate::menu::{self, ITEM_HEIGHT, draw_selection};
use crate::overlays::{Context, ROW_HEIGHT, Switcher};
use crate::pages::{self, draw_panel};
use crate::paint::{Area, LETTER, LINE, Paint, color, mix};
use crate::system::{Date, System};
use crate::text::Line;
use crate::windows::{Content, Window};
use crate::{Desktop, picture_scale};

fn cut(text: &[u8], most: usize) -> &[u8] {
    &text[..text.len().min(most)]
}

fn title<S: System>(window: &Window<S::Program>, system: &S) -> Line {
    match window.content {
        Content::Welcome => Line::new(b"Welcome"),
        Content::About => Line::new(b"About"),
        Content::Machine => Line::new(b"System Info"),
        Content::Files(_) => Line::new(b"Files"),
        Content::Program(program) => system.title(program),
        Content::Client(client) => system.client_title(client),
    }
}

fn draw_clock(surface: &mut Surface, layout: &Layout, date: Date) {
    let area = layout.clock();
    let Date { year, month, day, hour, minute, second } = date;
    let text = Line::format(format_args!("{year:04}-{month:02}-{day:02}  {hour:02}:{minute:02}:{second:02}"));
    surface.bar(area.x, area.y, area.width, area.height, color::TITLE);
    surface.glowing_border(area, color::CYAN);
    surface.label(area.x + 14, area.y + 4, text.get(), color::TEXT);
}

fn draw_client<S: System>(surface: &mut Surface, window: &Window<S::Program>, client: usize, system: &S) {
    let Area { x, y, .. } = window.canvas();
    let part = Rect::new(x, y, window.area.width - 8, window.area.height - 34);
    if !system.draw_client(client, &mut surface.part(part), x, y) {
        surface.label(x + 6, y + 6, b"waiting for a client to commit a surface...", color::DIM_TEXT);
    }
}

fn draw_program<S: System>(
    surface: &mut Surface,
    window: &Window<S::Program>,
    program: S::Program,
    is_focused: bool,
    system: &mut S,
) {
    let Area { x, y, width, height } = window.canvas();
    if let Some(size) = system.picture_size(program) {
        let room = window.picture_room();
        system.set_room(program, room);
        if system.follows_window(program) {
            return system.draw_picture(program, &mut surface.part(Rect::new(x, y, room[0], room[1])), x, y, 1);
        }
        return system.draw_picture(program, surface, x, y, picture_scale(size));
    }
    system.set_text_size(program, [width / LETTER, height / LINE]);
    system.draw_text(program, surface, x, y, is_focused);
}

impl<S: System> Desktop<S> {
    fn draw_content(&mut self, surface: &mut Surface, index: usize, is_focused: bool) {
        let window = &self.windows.list()[index];
        let area = window.area;
        let (x, y, width) = (area.x + 8, area.y + 34, area.width - 24);
        match &window.content {
            Content::Welcome => pages::draw_welcome(surface, x, y, width),
            Content::About => pages::draw_about(surface, x, y, width),
            Content::Machine => self.machine_page.draw(surface, area, &self.system),
            Content::Files(folder) => self.files.draw(folder, area, surface, &mut self.system),
            Content::Program(program) => draw_program(surface, window, *program, is_focused, &mut self.system),
            Content::Client(client) => draw_client(surface, window, *client, &self.system),
        }
    }

    fn draw_window(&mut self, surface: &mut Surface, index: usize) {
        let is_focused = index + 1 == self.windows.len();
        let area = self.windows.list()[index].area;
        let Area { x, y, width, height } = area;
        surface.bar(x, y, width, height, color::PANEL);
        self.draw_content(&mut surface.part(area.into()), index, is_focused);

        let window = &self.windows.list()[index];
        let [back, line, text, button] = if is_focused {
            [color::TITLE, color::MAGENTA, color::TEXT, color::RED]
        } else {
            [color::PANEL, color::BORDER, color::DIM_TEXT, color::BORDER]
        };
        let bar = window.title_bar();
        surface.bar(x, y, width, bar.height, back);
        surface.bar(x, bar.bottom() - 1, width, 1, line);
        icons::draw(surface, window.icon(), x + 8, y + 6);
        surface.label(x + 28, y + 6, title(window, &self.system).get(), text);
        let close = window.close_button();
        surface.bar(close.x, close.y, close.width, close.height, color::VOID);
        surface.outline(close, 1, button);
        surface.label(close.x + 3, close.y - 1, b"x", text);
        for inward in [4, 8, 12] {
            surface.bar(area.right() - inward, area.bottom() - 3, inward - 2, 2, color::BORDER);
        }
        surface.glowing_border(area, line);
        surface.bar(x + 1, bar.bottom(), width - 2, 1, line);
        if is_focused {
            surface.corners(area.grown(2), 8);
        }
    }

    fn draw_taskbar(&self, surface: &mut Surface) {
        let layout = &self.layout;
        let top = layout.taskbar_top();
        surface.bar(0, top, layout.width, TASKBAR, color::TITLE);
        surface.bar(0, top, layout.width, 2, color::CYAN);
        let start = layout.start_button();
        let [back, border] = match self.overlays.menu {
            Some(_) => [color::PANEL, color::MAGENTA],
            None => [color::TITLE, color::CYAN],
        };
        surface.bar(start.x, start.y, start.width, start.height, back);
        surface.glowing_border(start, border);
        for (right, down) in [(0, 0), (6, 0), (0, 6), (6, 6)] {
            surface.bar(start.x + 9 + right, start.y + 7 + down, 4, 4, color::TEXT);
        }
        surface.label(start.x + 26, start.y + 4, b"Apps", color::TEXT);
        for (index, window) in self.windows.list().iter().enumerate() {
            let Some(chip) = layout.chip(index) else { break };
            let is_focused = index + 1 == self.windows.len();
            let [back, border] =
                if is_focused { [color::TITLE, color::MAGENTA] } else { [color::PANEL, color::BORDER] };
            surface.bar(chip.x, chip.y, chip.width, chip.height, back);
            surface.glowing_border(chip, border);
            icons::draw(surface, window.icon(), chip.x + 6, chip.y + 5);
            let color = if window.is_hidden { color::DIM_TEXT } else { color::TEXT };
            surface.label(chip.x + 26, chip.y + 4, cut(title(window, &self.system).get(), 12), color);
        }
        if let Some(area) = layout.workspaces() {
            self.draw_workspaces(surface, area);
        }
        draw_clock(surface, layout, self.system.date());
        if let Some(area) = layout.status() {
            surface.bar(area.x, area.y, area.width, area.height, color::TITLE);
            surface.glowing_border(area, color::DIM_TEXT);
            surface.label(area.x + 14, area.y + 4, self.status.get(), color::TEXT);
        }
    }

    fn draw_workspaces(&self, surface: &mut Surface, area: Area) {
        surface.bar(area.x, area.y, area.width, area.height, color::PANEL);
        surface.glowing_border(area, color::BORDER);
        for (index, digit) in (b'1'..=b'4').enumerate() {
            let x = area.x + 4 + index as i32 * WORKSPACE_WIDTH;
            let is_current = index == self.windows.current();
            if is_current {
                surface.bar(x, area.y + 3, 14, area.height - 6, color::SELECTED);
            }
            let color = match self.windows.count_in(index) {
                _ if is_current => color::MAGENTA,
                0 => color::BORDER,
                _ => color::DIM_TEXT,
            };
            surface.label(x + 4, area.y + 4, &[digit], color);
        }
    }

    fn draw_context(&self, surface: &mut Surface, context: &Context) {
        let rows: &[&str] = match context.window.map(|index| self.windows.list().get(index)) {
            None => &["Show Desktop", "Show All Windows", "Change Wallpaper"],
            Some(None) => return,
            Some(Some(window)) if window.restores_to.is_some() => {
                &["Restore", "Minimize", "Snap Left", "Snap Right", "Close"]
            }
            Some(Some(_)) => &["Maximize", "Minimize", "Snap Left", "Snap Right", "Close"],
        };
        let area = context.area;
        surface.bar(area.x, area.y, area.width, area.height, color::PANEL);
        surface.bar(area.x, area.y, area.width, 2, color::CYAN);
        surface.glowing_border(area, color::CYAN);
        let pointer = self.system.pointer();
        let selected = context.row_at([pointer.x, pointer.y]);
        for (index, row) in rows.iter().enumerate() {
            let y = area.y + 2 + index as i32 * ROW_HEIGHT;
            let is_selected = selected == Some(index);
            if is_selected {
                draw_selection(surface, Area::new(area.x + 2, y, area.width - 4, ROW_HEIGHT));
            }
            let color = if is_selected { color::TEXT } else { color::DIM_TEXT };
            surface.label(area.x + 12, y + 3, row.as_bytes(), color);
        }
    }

    fn draw_switcher(&self, surface: &mut Surface, switcher: &Switcher) {
        let windows = self.windows.list();
        let size = [320, windows.len().max(1) as i32 * ITEM_HEIGHT + 40];
        let screen = [self.layout.width, self.layout.taskbar_top()];
        let [x, y] = draw_panel(surface, screen, size, "Windows");
        if windows.is_empty() {
            return surface.label(x + 16, y + 34, b"(no windows)", color::DIM_TEXT);
        }
        for (index, window) in windows.iter().enumerate() {
            let y = y + 30 + index as i32 * ITEM_HEIGHT;
            let is_selected = index == switcher.selected;
            if is_selected {
                draw_selection(surface, Area::new(x + 4, y, size[0] - 8, ITEM_HEIGHT));
            }
            icons::draw(surface, window.icon(), x + 10, y + 5);
            let mut line = Line::new(cut(title(window, &self.system).get(), 28));
            if window.is_hidden {
                line.add(b" (min)");
            }
            let color = if is_selected { color::TEXT } else { color::DIM_TEXT };
            surface.label(x + 32, y + 4, line.get(), color);
        }
    }

    fn draw_overlays(&self, surface: &mut Surface) {
        if let Some(selected) = self.overlays.menu {
            menu::draw(surface, &self.layout, selected);
        }
        if let Some(context) = &self.overlays.context {
            self.draw_context(surface, context);
        }
        if self.overlays.shows_help {
            pages::draw_help(surface, [self.layout.width, self.layout.taskbar_top()]);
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
        let screen = Area::new(0, 0, self.layout.width, self.layout.height);
        self.on_scene(|desktop, surface| desktop.draw_part(surface, screen));
    }

    fn is_covered(&self, index: usize, part: Area) -> bool {
        const FRAME: i32 = 2;
        let windows = self.windows.list();
        let seen = windows[index].area.grown(FRAME).and(part);
        seen.is_empty() || windows[index + 1..].iter().any(|above| !above.is_hidden && above.area.holds(seen))
    }

    pub fn draw_part(&mut self, surface: &mut Surface, part: Area) {
        let part = part.and(Area::new(0, 0, self.layout.width, self.layout.height));
        if part.is_empty() {
            return;
        }
        if !self.windows.list().iter().any(|window| !window.is_hidden && window.area.holds(part)) {
            self.system.copy_wallpaper(surface, part.into());
        }
        let surface = &mut surface.part(part.into());
        for index in 0..self.windows.len() {
            if !self.windows.list()[index].is_hidden && !self.is_covered(index, part) {
                self.draw_window(surface, index);
            }
        }
        if let Some(half) = self.snaps_to {
            let area = self.layout.half(half);
            surface.change(area.into(), |color| mix(color, color::MAGENTA, 22, 100));
            surface.outline(area, 2, color::MAGENTA);
            surface.corners(area, 22);
        }
        if part.bottom() > self.layout.taskbar_top() {
            self.draw_taskbar(surface);
        }
        self.draw_overlays(surface);
    }
}
