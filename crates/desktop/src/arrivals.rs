use crate::Desktop;
use crate::layout::{Half, TASKBAR};
use crate::paint::{Area, LETTER, LINE};
use crate::picture_scale;
use crate::system::{Change, System, Wish};
use crate::windows::{Content, TITLE_HEIGHT, Window};

const USUAL_TEXT_SIZE: [i32; 2] = [80, 25];
const MOST_CLIENT_PROCESSES: usize = 16;

impl<S: System> Desktop<S> {
    pub fn meet_programs(&mut self) {
        while self.windows.has_room()
            && let Some(program) = self.system.next_new_program()
        {
            self.open_program(program);
            self.needs_drawing = true;
        }
    }

    fn open_program(&mut self, program: S::Program) {
        let title = self.system.title(program);
        let title = core::str::from_utf8(title.get()).unwrap_or("?");
        let process = self.system.process(program);
        if let Some(other) = self.system.shown_in(program) {
            let other = self.system.process(other);
            return self.system.log(format_args!(
                "[desktop] '{title}' (pid {process}) gets NO window: its output is routed to pid {other}'s"
            ));
        }
        self.system.log(format_args!("[desktop] window for '{title}' (pid {process})"));
        self.opened += 1;
        let step = self.opened % 5 * 22;
        let screen = self.layout.width;
        let margin = screen / 24;
        let x = margin + screen * 30 / 100 + margin / 2 + step;
        let [width, height] = [USUAL_TEXT_SIZE[0] * LETTER + 14, USUAL_TEXT_SIZE[1] * LINE + TITLE_HEIGHT + 14];
        let end = [screen - margin / 2, self.layout.taskbar_top() - margin / 2];
        let area = Area::new(x, margin + step, width, height).moved_inside(margin / 2, end);
        let is_hidden = self.has_client_window;
        if is_hidden {
            self.system.log(format_args!(
                "[desktop] '{title}' (pid {process}) opens MINIMIZED: a Wayland client owns the display"
            ));
        }
        self.windows.open(Window { is_hidden, ..Window::new(area, Content::Program(program)) });
    }

    pub fn meet_clients(&mut self) {
        for index in 0..S::MOST_CLIENTS {
            self.fit_client(index);
            if self.windows.has_room() {
                self.open_client(index);
            }
            self.answer_wish(index);
            self.ask_for_size(index);
            self.note_client_changes(index);
            self.hide_terminal_of(index);
        }
    }

    /// A client whose window nobody sees gets no answer to its pictures, so it stops drawing them.
    fn note_client_changes(&mut self, client: usize) {
        let place = self.windows.list().iter().position(|window| window.client() == Some(client));
        let Some(index) = place.filter(|&index| !self.windows.list()[index].is_hidden) else {
            if !self.windows.everywhere().any(|window| window.client() == Some(client)) {
                while self.system.take_client_change(client).is_some() {}
            }
            return;
        };
        while let Some(change) = self.system.take_client_change(client) {
            let canvas = self.windows.list()[index].canvas();
            match change {
                Change::Window => self.note_window(index),
                Change::Part { place: [x, y], size: [width, height] } => {
                    self.note_change(Area::new(canvas.x + x, canvas.y + y, width, height).and(canvas));
                }
            }
        }
    }

    fn answer_wish(&mut self, client: usize) {
        let Some(wish) = self.system.take_client_wish(client) else { return };
        let whole = self.layout.half(Half::Both);
        let Some(window) = self.windows.list_mut().iter_mut().find(|window| window.client() == Some(client)) else {
            return;
        };
        match (wish, window.restores_to) {
            (Wish::Fill, None) => window.put(whole),
            (Wish::Restore, Some(before)) => (window.area, window.restores_to) = (before, None),
            _ => return,
        }
        self.needs_drawing = true;
    }

    fn ask_for_size(&mut self, client: usize) {
        if self.mouse.resizes_window() {
            return;
        }
        let Some(actual) = self.client_size(client) else { return };
        let Some(window) = self.windows.list_mut().iter_mut().find(|window| window.client() == Some(client)) else {
            return;
        };
        let canvas = window.canvas();
        let size = [canvas.width, canvas.height];
        if size != actual && size != window.asked_client_size {
            window.asked_client_size = size;
            let is_filled = window.restores_to.is_some();
            self.system.resize_client(client, size, is_filled);
        }
    }

    fn client_size(&self, index: usize) -> Option<[i32; 2]> {
        let client = self.system.client(index).filter(|client| client.has_window)?;
        Some(client.size).filter(|size| !size.contains(&0))
    }

    fn client_area(&self, [width, height]: [i32; 2], [x, y]: [i32; 2]) -> Area {
        let [screen, screen_height] = [self.layout.width, self.layout.height];
        let whole = [(width + 14).min(screen - 8), (height + TITLE_HEIGHT + 14).min(screen_height - 8)];
        Area::new(x, y, whole[0], whole[1]).moved_inside(2, [screen - 4, screen_height - TASKBAR - 4])
    }

    /// The first picture of a program that draws with the graphics card is a single dot.
    fn fit_client(&mut self, index: usize) {
        let Some(size) = self.client_size(index) else { return };
        let is_old =
            |window: &&mut Window<S::Program>| window.client() == Some(index) && window.fits_client_size != size;
        let Some(window) = self.windows.list_mut().iter_mut().find(is_old) else { return };
        window.fits_client_size = size;
        if window.restores_to.is_none() {
            let place = [window.area.x, window.area.y];
            let area = self.client_area(size, place);
            self.windows.list_mut().iter_mut().filter(|window| window.client() == Some(index)).for_each(|window| {
                window.area = area;
            });
        }
        self.needs_drawing = true;
    }

    fn open_client(&mut self, index: usize) {
        let Some(size) = self.client_size(index) else { return };
        if self.windows.everywhere().any(|window| window.client() == Some(index)) {
            return;
        }
        self.opened += 1;
        let step = self.opened % 6 * 26;
        let ([width, height], area) = (size, self.client_area(size, [150 + step, 60 + step]));
        let mut window = Window { fits_client_size: size, ..Window::new(area, Content::Client(index)) };
        if [window.canvas().width, window.canvas().height] != size {
            window.put(self.layout.half(Half::Both));
        }
        let canvas = window.canvas();
        let title = self.system.client_title(index);
        self.system.log(format_args!(
            "[wl] desktop window for client slot {index}: {width}x{height} at {},{} (content origin {},{}) ('{}')",
            area.x,
            area.y,
            canvas.x,
            canvas.y,
            core::str::from_utf8(title.get()).unwrap_or("?")
        ));
        self.windows.open(window);
        self.has_client_window = true;
        self.needs_drawing = true;
    }

    /// The client draws its own window, so the one with its output is only in the way.
    fn hide_terminal_of(&mut self, index: usize) {
        let Some(client) = self.system.client(index).filter(|client| client.process > 0) else { return };
        let is_known = self.client_processes.contains(&client.process);
        if !is_known && self.client_processes.len() < MOST_CLIENT_PROCESSES {
            self.client_processes.push(client.process);
            self.needs_drawing = true;
        }
        for window in self.windows.list_mut() {
            let is_its = window.program().is_some_and(|program| self.system.process(program) == client.process);
            if is_its && !window.is_hidden {
                window.is_hidden = true;
                if !is_known {
                    self.system.log(format_args!(
                        "[desktop] pid {} is a Wayland client, so its terminal window is minimized -- it draws its own",
                        client.process
                    ));
                }
            }
        }
    }

    pub fn meet_pages(&mut self) {
        while let Some(address) = self.system.next_page() {
            self.system.start("webview", Some(address.get()));
            self.needs_drawing = true;
        }
    }

    pub fn fit_pictures(&mut self) {
        let end = [self.layout.width, self.layout.taskbar_top()];
        for index in 0..self.windows.len() {
            let Some(program) = self.windows.list()[index].program() else { continue };
            if self.system.take_change(program) {
                self.note_window(index);
            }
            let window = &mut self.windows.list_mut()[index];
            let Some(size) = self.system.picture_size(program) else { continue };
            if self.system.follows_window(program) {
                continue;
            }
            let scale = picture_scale(size);
            let [width, height] = [size[0] * scale + 12, size[1] * scale + TITLE_HEIGHT + 12];
            if [window.area.width, window.area.height] != [width, height] {
                window.area = Area { width, height, ..window.area }.moved_inside(0, end);
                self.needs_drawing = true;
            }
        }
    }
}
