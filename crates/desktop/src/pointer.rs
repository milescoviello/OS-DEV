use crate::layout::Half;
use crate::overlays::Context;
use crate::paint::{Area, LETTER, LINE};
use crate::system::{Pointer, System};
use crate::windows::{Content, TITLE_HEIGHT};
use crate::{Desktop, menu, picture_scale};

const LEFT: u32 = 1;
const RIGHT: u32 = 2;
const MIDDLE: u32 = 4;
const DOUBLE_CLICK_MS: u64 = 400;
const DOUBLE_CLICK_DISTANCE: i32 = 8;
const DRAG_DISTANCE: i32 = 3;

#[derive(Clone, Copy, Default)]
enum Held {
    #[default]
    Nothing,
    Title {
        window: usize,
        grip: [i32; 2],
        from: [i32; 2],
    },
    Corner(usize),
    Text(usize),
    ScrollBar(usize),
}

#[derive(Clone, Copy)]
struct Click {
    ms: u64,
    place: [i32; 2],
}

#[derive(Default)]
struct Clicks(Option<Click>);

#[derive(Default)]
pub struct Mouse {
    now: Option<Pointer>,
    before: Option<Pointer>,
    held: Held,
    on_title: Clicks,
    on_text: Clicks,
    client: Option<usize>,
    pub(crate) held_at: Option<[i32; 2]>,
}

fn is_near(a: [i32; 2], b: [i32; 2], distance: i32) -> bool {
    (a[0] - b[0]).abs() < distance && (a[1] - b[1]).abs() < distance
}

impl Clicks {
    fn is_second(&mut self, ms: u64, place: [i32; 2]) -> bool {
        let is_second = self.0.is_some_and(|click| {
            ms / 10 - click.ms / 10 < DOUBLE_CLICK_MS / 10 && is_near(click.place, place, DOUBLE_CLICK_DISTANCE)
        });
        self.0 = (!is_second).then_some(Click { ms, place });
        is_second
    }
}

impl Mouse {
    pub fn release(&mut self) {
        self.held = Held::Nothing;
    }

    pub fn moves_window(&self) -> bool {
        matches!(self.held, Held::Title { .. } | Held::Corner(_))
    }

    pub fn resizes_window(&self) -> bool {
        matches!(self.held, Held::Corner(_))
    }

    pub fn has_changed(&self) -> bool {
        self.now != self.before
    }

    pub fn keep(&mut self) {
        self.before = self.now;
    }

    fn was_down(&self, button: u32) -> bool {
        self.before.is_some_and(|before| before.buttons & button != 0)
    }
}

impl<S: System> Desktop<S> {
    pub fn read_pointer(&mut self) {
        let moved = self.system.take_pointer_movement();
        let pointer = self.held_pointer(self.system.pointer(), moved);
        self.mouse.now = Some(pointer);
        let place = [pointer.x, pointer.y];
        self.tell_focused_program(pointer, moved);
        self.tell_client(pointer);
        let turns = self.system.take_wheel_turns();
        if turns != 0 && self.overlays.menu.is_none() && !self.overlays.shows_help {
            self.turn_wheel(place, turns);
        }
        let is_pressed = |button| pointer.buttons & button != 0;
        if is_pressed(MIDDLE) && !self.mouse.was_down(MIDDLE) {
            self.paste_at(place);
        }
        if is_pressed(RIGHT) && !self.mouse.was_down(RIGHT) {
            self.open_context(place);
        }
        match (is_pressed(LEFT), self.mouse.was_down(LEFT)) {
            (true, false) => self.press_left(place),
            (false, true) => self.release_left(place),
            _ => {}
        }
        if is_pressed(LEFT) {
            self.drag(place);
        }
        if !matches!(self.mouse.held, Held::Title { .. }) {
            self.snap_to(None);
        }
        if is_pressed(LEFT) {
            self.resize(place);
        }
    }

    fn snap_to(&mut self, half: Option<Half>) {
        self.needs_drawing |= self.snaps_to != half;
        self.snaps_to = half;
    }

    /// While a client holds the pointer, it stays where it was, and the client hears how the mouse moves.
    fn held_pointer(&mut self, pointer: Pointer, [right, up]: [i32; 2]) -> Pointer {
        let front = self.windows.focused().map(|index| &self.windows.list()[index]);
        let client = front.and_then(|window| Some((window.client()?, window.canvas())));
        let Some((_, canvas)) = client.filter(|&(client, _)| self.system.holds_pointer(client)) else {
            self.mouse.held_at = None;
            return pointer;
        };
        let is_inside = canvas.has([pointer.x, pointer.y]);
        let middle = [canvas.x + canvas.width / 2, canvas.y + canvas.height / 2];
        let first = if is_inside { [pointer.x, pointer.y] } else { middle };
        let [x, y] = *self.mouse.held_at.get_or_insert(first);
        if [right, up] != [0, 0] {
            self.system.move_client_by([right, -up]);
        }
        Pointer { x, y, ..pointer }
    }

    fn tell_focused_program(&mut self, pointer: Pointer, moved: [i32; 2]) {
        let Some(index) = self.windows.focused() else { return };
        let window = &self.windows.list()[index];
        if let Some(client) = window.client() {
            return self.system.focus_client(client);
        }
        let Some(program) = window.program() else { return };
        let Some(size) = self.system.picture_size(program) else { return };
        let (canvas, scale) =
            (window.canvas(), if self.system.follows_window(program) { 1 } else { picture_scale(size) });
        let place = [(pointer.x - canvas.x) / scale, (pointer.y - canvas.y) / scale];
        let is_inside = Area::new(0, 0, size[0], size[1]).has(place);
        self.system.point(program, is_inside.then_some(place), pointer.buttons);
        self.system.move_pointer(program, moved);
    }

    fn client_at(&self, place: [i32; 2]) -> Option<(usize, [i32; 2])> {
        let window = &self.windows.list()[self.windows.at(place)?];
        let canvas = window.canvas();
        let is_covered = self.overlays.menu.is_some() || self.overlays.shows_help;
        let client = window.client().filter(|_| !is_covered && canvas.has(place))?;
        Some((client, [place[0] - canvas.x, place[1] - canvas.y]))
    }

    fn tell_client(&mut self, pointer: Pointer) {
        let Some((client, [x, y])) = self.client_at([pointer.x, pointer.y]) else {
            if self.mouse.client.take().is_some() {
                self.system.pointer_left_client();
                self.system.set_client_under_pointer(None);
            }
            return;
        };
        if self.mouse.client != Some(client) {
            if self.mouse.client.is_some() {
                self.system.pointer_left_client();
            }
            self.system.set_client_under_pointer(Some(client));
            self.mouse.client = Some(client);
        }
        if self.mouse.before.is_none_or(|before| [before.x, before.y] != [pointer.x, pointer.y]) {
            self.system.pointer_moved_in_client(x, y);
        }
        for button in [LEFT, RIGHT, MIDDLE] {
            let is_pressed = pointer.buttons & button != 0;
            if is_pressed != self.mouse.was_down(button) {
                self.system.press_button_in_client(x, y, button, is_pressed);
            }
        }
    }

    fn turn_wheel(&mut self, place: [i32; 2], turns: i32) {
        const MOST_TURNS: i32 = 8;
        const LINES: i32 = 3;
        let Some(index) = self.windows.at(place) else { return };
        let window = &self.windows.list()[index];
        let turns = turns.clamp(-MOST_TURNS, MOST_TURNS);
        if window.client().is_some() {
            let canvas = window.canvas();
            let [x, y] = [place[0] - canvas.x, place[1] - canvas.y].map(|at| at.max(0));
            return self.system.turn_wheel_in_client(x, y, -turns);
        }
        let Some(program) = window.program() else { return };
        if self.system.picture_size(program).is_some() {
            return self.system.turn_wheel(program, turns);
        }
        let is_up = turns > 0;
        let (key, count) = if self.system.hides_caret(program) {
            (if is_up { crate::keys::UP } else { crate::keys::DOWN }, turns.abs() * LINES)
        } else {
            (if is_up { crate::keys::PAGE_UP } else { crate::keys::PAGE_DOWN }, turns.abs())
        };
        (0..count).for_each(|_| self.system.press(program, key));
        self.needs_drawing = true;
    }

    fn text_program_at(&self, index: usize) -> Option<S::Program> {
        let program = self.windows.list()[index].program()?;
        self.system.picture_size(program).is_none().then_some(program)
    }

    fn paste_at(&mut self, place: [i32; 2]) {
        if let Some(program) = self.windows.at(place).and_then(|index| self.text_program_at(index)) {
            self.system.paste(program);
            self.needs_drawing = true;
        }
    }

    fn open_context(&mut self, place: [i32; 2]) {
        if self.overlays.is_any_open() {
            self.overlays.close();
            return self.needs_drawing = true;
        }
        let window = match self.windows.at(place) {
            Some(index) if self.windows.list()[index].title_bar().has(place) => {
                self.raise(index);
                Some(self.windows.len() - 1)
            }
            None if place[1] < self.layout.taskbar_top() => None,
            _ => return,
        };
        self.overlays.context = Some(Context::new(&self.layout, window, place));
        self.needs_drawing = true;
    }

    fn press_left(&mut self, place: [i32; 2]) {
        if self.overlays.shows_help {
            self.overlays.shows_help = false;
            self.needs_drawing = true;
        } else if let Some(context) = self.overlays.context.take() {
            self.needs_drawing = true;
            if let Some(row) = context.row_at(place) {
                self.choose(&context, row);
            }
        } else if self.overlays.menu.take().is_some() {
            self.needs_drawing = true;
            if let Some(index) = menu::at(&self.layout, place) {
                self.open(menu::item(index));
            }
        } else if self.layout.start_button().has(place) {
            self.overlays.menu = Some(0);
            self.needs_drawing = true;
        } else if place[1] >= self.layout.start_button().y {
            self.press_taskbar(place[0]);
        } else if let Some(index) = self.windows.at(place) {
            self.press_window(index, place);
            self.needs_drawing = true;
        }
    }

    fn choose(&mut self, context: &Context, row: usize) {
        let Some(index) = context.window else { return self.choose_for_desktop(row) };
        let Some(window) = self.windows.list_mut().get_mut(index) else { return };
        match row {
            0 => window.fill_or_restore(self.layout.half(Half::Both)),
            1 => {
                self.windows.hide(index);
            }
            2 => window.put(self.layout.half(Half::Left)),
            3 => window.put(self.layout.half(Half::Right)),
            _ => self.close_window(index),
        }
    }

    fn choose_for_desktop(&mut self, row: usize) {
        match row {
            0 | 1 => self.windows.list_mut().iter_mut().for_each(|window| window.is_hidden = row == 0),
            _ => self.show_next_wallpaper(),
        }
    }

    fn show_next_wallpaper(&mut self) {
        let count = self.files.list(b"/", &mut self.system).len();
        for index in (0..count).map(|step| (self.next_wallpaper + step) % count) {
            let name = self.files.list(b"/", &mut self.system)[index].name;
            if crate::files::is_picture(name.get()) && self.system.set_wallpaper(name.get()) {
                self.next_wallpaper = (index + 1) % count;
                return;
            }
        }
    }

    fn press_taskbar(&mut self, x: i32) {
        if x >= self.layout.clock().x {
            self.system.start("calendar", None);
            return self.needs_drawing = true;
        }
        let chips = (0..self.windows.len()).map_while(|index| self.layout.chip(index));
        if let Some(index) = chips.enumerate().find(|(_, chip)| (chip.x..chip.right()).contains(&x)) {
            self.raise(index.0);
            self.needs_drawing = true;
        }
    }

    fn press_window(&mut self, index: usize, place: [i32; 2]) {
        let window = &self.windows.list()[index];
        if window.close_button().has(place) {
            return self.close_window(index);
        }
        let is_on_grip = window.grip().has(place);
        self.raise(index);
        let front = self.windows.len() - 1;
        if is_on_grip {
            return self.mouse.held = Held::Corner(front);
        }
        let ms = self.system.ms();
        let Some(window) = self.windows.front_mut() else { return };
        let area = window.area;
        if window.title_bar().has(place) {
            if self.mouse.on_title.is_second(ms, place) {
                return self.fill_or_restore_front();
            }
            let grip = [place[0] - area.x, place[1] - area.y];
            return self.mouse.held = Held::Title { window: front, grip, from: place };
        }
        if let Content::Files(folder) = &mut window.content {
            return self.files.click(folder, area, place[1], &mut self.system);
        }
        if let Some(program) = self.text_program_at(front) {
            self.press_text(program, front, place, ms);
        }
    }

    fn press_text(&mut self, program: S::Program, front: usize, [x, y]: [i32; 2], ms: u64) {
        let canvas = self.windows.list()[front].canvas();
        let [columns, lines] = self.system.text_size(program);
        let bar = Area::new(canvas.x + columns * LETTER - 3, canvas.y, 11, lines * LINE);
        if bar.has([x, y]) {
            self.system.scroll_to(program, y - canvas.y, bar.height);
            return self.mouse.held = Held::ScrollBar(front);
        }
        let [row, column] = [(y - canvas.y) / LINE, (x - canvas.x) / LETTER];
        if self.mouse.on_text.is_second(ms, [x, y]) {
            self.system.select_word(program, row, column);
        } else {
            self.system.select(program, row, column);
            self.mouse.held = Held::Text(front);
        }
    }

    fn release_left(&mut self, place: [i32; 2]) {
        match self.mouse.held {
            Held::Title { window, from, .. } if !is_near(place, from, DRAG_DISTANCE + 1) => {
                let half = self.layout.half_at(place);
                let area = half.map(|half| self.layout.half(half));
                let window = &mut self.windows.list_mut()[window];
                if let Some(area) = area.filter(|_| half != Some(Half::Both) || window.restores_to.is_none()) {
                    window.put(area);
                }
            }
            Held::Text(window) => {
                if let Some(program) = self.windows.list()[window].program() {
                    self.system.copy_selection(program);
                }
            }
            _ => {}
        }
        self.snaps_to = None;
        self.mouse.release();
        self.needs_drawing = true;
    }

    fn drag(&mut self, [x, y]: [i32; 2]) {
        match self.mouse.held {
            Held::ScrollBar(window) => {
                let window = &self.windows.list()[window];
                let Some(program) = window.program() else { return };
                let height = self.system.text_size(program)[1] * LINE;
                self.system.scroll_to(program, y - window.canvas().y, height);
                self.needs_drawing = true;
            }
            Held::Text(window) => {
                let window = &self.windows.list()[window];
                let Some(program) = window.program() else { return };
                let canvas = window.canvas();
                self.system.select_to(program, (y - canvas.y) / LINE, (x - canvas.x) / LETTER);
                self.needs_drawing = true;
            }
            Held::Title { window, mut grip, from } if !is_near([x, y], from, DRAG_DISTANCE + 1) => {
                let lowest = self.layout.taskbar_top() - TITLE_HEIGHT;
                let dragged = &mut self.windows.list_mut()[window];
                if let Some(before) = dragged.restores_to.take() {
                    dragged.area = before;
                    grip = [before.width / 2, TITLE_HEIGHT / 2];
                    self.mouse.held = Held::Title { window, grip, from };
                }
                dragged.area.x = x - grip[0];
                dragged.area.y = (y - grip[1]).clamp(0, lowest);
                self.snap_to(self.layout.half_at([x, y]));
            }
            _ => {}
        }
    }

    fn resize(&mut self, [x, y]: [i32; 2]) {
        let Held::Corner(window) = self.mouse.held else { return };
        let window = &mut self.windows.list_mut()[window];
        let fixed = window.program().filter(|&program| !self.system.follows_window(program));
        let least = match fixed.and_then(|program| self.system.picture_size(program)) {
            Some(size) => {
                let scale = picture_scale(size);
                [size[0] * scale + 14, size[1] * scale + TITLE_HEIGHT + 14]
            }
            None => window.least_size(),
        };
        window.area.width = (x - window.area.x).max(least[0]);
        window.area.height = (y - window.area.y).max(least[1]);
        window.restores_to = None;
    }
}
