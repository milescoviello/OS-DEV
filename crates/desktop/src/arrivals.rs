use crate::Desktop;
use crate::layout::{BAR, Half};
use crate::paint::{Area, LETTER, LINE};
use crate::picture_scale;
use crate::system::{Change, System, Wish};
use crate::windows::{Content, Window};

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
        let content = Content::Program(program);
        let area =
            self.place_for(Window::size_around(&content, [USUAL_TEXT_SIZE[0] * LETTER, USUAL_TEXT_SIZE[1] * LINE]));
        let is_hidden = self.has_client_window;
        if is_hidden {
            self.system.log(format_args!(
                "[desktop] '{title}' (pid {process}) opens MINIMIZED: a Wayland client owns the display"
            ));
        }
        let app = self.started.take();
        let opened_at = self.system.ms();
        self.windows.open(Window { is_hidden, app, opened_at, ..Window::new(area, content) });
    }

    fn free_area(&self) -> Area {
        const MARGIN: i32 = 12;
        let room = self.layout.room();
        Area { height: self.layout.dock(1).y - room.y, ..room }.grown(-MARGIN)
    }

    fn shrink_into_free_area(&mut self, index: usize) {
        let free = self.free_area();
        let area = &mut self.windows.list_mut()[index].area;
        let (width, height) = (area.width.min(free.width), area.height.min(free.height));
        *area = Area { width, height, ..*area }.moved_inside([free.x, free.y], [free.right(), free.bottom()]);
        self.needs_drawing = true;
    }

    pub fn place_for(&mut self, size: [i32; 2]) -> Area {
        const STEP: i32 = 26;
        let step = (self.opened % 5 - 2) * STEP;
        let free = self.free_area();
        let area = free.in_the_middle_of(size);
        Area { x: area.x + step, y: area.y + step, ..area }
            .moved_inside([free.x, free.y], [free.right(), free.bottom()])
    }

    pub fn meet_clients(&mut self) {
        for index in 0..S::MOST_CLIENTS {
            self.note_frame(index);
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
        let (whole, screen) = (self.layout.half(Half::Both), self.layout.screen());
        let Some(window) = self.windows.list_mut().iter_mut().find(|window| window.client() == Some(client)) else {
            return;
        };
        match wish {
            Wish::Fill if window.has_whole_screen || window.restores_to.is_none() => {
                window.has_whole_screen = false;
                window.put(whole);
            }
            Wish::WholeScreen if !window.has_whole_screen => {
                window.put(screen);
                window.has_whole_screen = true;
            }
            Wish::Restore if window.restores_to.is_some() => _ = window.restore(),
            Wish::Hide => window.is_hidden = true,
            Wish::Move => return self.start_moving_front(),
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

    fn note_frame(&mut self, index: usize) {
        let draws_own_frame = self.system.client(index).is_some_and(|client| client.draws_own_frame);
        let windows = self.windows.everywhere_mut().filter(|window| window.client() == Some(index));
        for window in windows.filter(|window| window.draws_own_frame != draws_own_frame) {
            window.draws_own_frame = draws_own_frame;
            self.needs_drawing = true;
        }
    }

    fn client_size(&self, index: usize) -> Option<[i32; 2]> {
        let client = self.system.client(index).filter(|client| client.has_window)?;
        Some(client.size).filter(|size| !size.contains(&0))
    }

    /// The first picture of a program that draws with the graphics card is a single dot.
    fn fit_client(&mut self, index: usize) {
        let Some(size) = self.client_size(index) else { return };
        let is_old =
            |window: &&mut Window<S::Program>| window.client() == Some(index) && window.fits_client_size != size;
        let Some(window) = self.windows.list_mut().iter_mut().find(is_old) else { return };
        window.fits_client_size = size;
        let canvas = window.canvas();
        self.needs_drawing = true;
        if window.restores_to.is_none() && [canvas.width, canvas.height] != size {
            let (area, whole) = (self.client_area(index, size), self.layout.half(Half::Both));
            let smaller = self.smaller_than_free(area);
            for window in self.windows.list_mut().iter_mut().filter(|window| window.client() == Some(index)) {
                window.area = smaller.unwrap_or(area);
                if smaller.is_some() {
                    window.put(whole);
                }
            }
        }
    }

    fn smaller_than_free(&self, area: Area) -> Option<Area> {
        let free = self.free_area();
        let is_too_large = area.width > free.width || area.height > free.height;
        is_too_large.then(|| free.in_the_middle_of([free.width * 9 / 10, free.height * 9 / 10]))
    }

    fn client_area(&mut self, index: usize, size: [i32; 2]) -> Area {
        let [width, height] = match self.system.client(index) {
            Some(client) if client.draws_own_frame => size.map(|side| side + 2),
            _ => Window::<S::Program>::size_around(&Content::Client(index), size),
        };
        let room = self.layout.room();
        self.place_for([width.min(room.width), height.min(room.height)])
    }

    fn open_client(&mut self, index: usize) {
        let Some(size) = self.client_size(index) else { return };
        if self.windows.everywhere().any(|window| window.client() == Some(index)) {
            return;
        }
        self.opened += 1;
        let ([width, height], area) = (size, self.client_area(index, size));
        let draws_own_frame = self.system.client(index).is_some_and(|client| client.draws_own_frame);
        let new = Window::new(area, Content::Client(index));
        let mut window = Window { fits_client_size: size, draws_own_frame, ..new };
        if let Some(smaller) = self.smaller_than_free(area) {
            window.area = smaller;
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
        let end = [self.layout.width, self.layout.height];
        for index in 0..self.windows.len() {
            let Some(program) = self.windows.list()[index].program() else { continue };
            if self.system.take_change(program) {
                self.note_program(index, program);
            }
            let window = &mut self.windows.list_mut()[index];
            let Some(size) = self.system.picture_size(program) else { continue };
            if self.system.follows_window(program) {
                if core::mem::take(&mut window.fits_client_size) != [0, 0] {
                    self.shrink_into_free_area(index);
                }
                continue;
            }
            let [width, height] = Window::size_around(&window.content, size.map(|side| side * picture_scale(size)));
            if [window.area.width, window.area.height] == [width, height] {
                continue;
            }
            self.needs_drawing = true;
            if core::mem::replace(&mut window.fits_client_size, size) == [0, 0] {
                let area = self.place_for([width, height]);
                self.windows.list_mut()[index].area = area;
            } else {
                window.area = Area { width, height, ..window.area }.moved_inside([0, BAR], end);
            }
        }
    }
}
