use std::cell::RefCell;
use std::fmt;
use std::string::String;
use std::vec::Vec;

use draw::{Layer, Rect, Surface};
use testkit::{Fold, Rng};

use crate::system::{
    self, Apps, Change, Client, Clients, Date, Disk, Entry, Files, Key, Pointer, Programs, Status, System, Wish,
};
use crate::text::{Line, Path};
use crate::{Installed, Picture, entry, wallpaper};

pub const WIDTH: usize = 900;
pub const HEIGHT: usize = 600;
pub const PROGRAMS: usize = 4;
pub const CLIENTS: usize = 2;
pub const PICTURE: usize = 512;

const NAMES: [&str; 24] = [
    "NOTES.TXT",
    "PIC.PNG",
    "SONG.WAV",
    "A.C",
    "B.JS",
    "DIR/",
    "SUB/",
    "RUN.SH",
    "GAME.NES",
    "X.GZ",
    "README",
    "Y.BMP",
    "PHOTO.JPG",
    "LOGO.SVG",
    "L.JPEG",
    "ANIM.GIF",
    "TOOL.ELF",
    "lower.txt",
    "small.png",
    "M.MARKDOWN",
    "a-long-name-with-many-characters.html",
    "old/",
    "Z.ZIP",
    "W.LOG",
];

#[derive(Clone, Copy, Default)]
pub struct Program {
    pub is_used: bool,
    pub is_alive: bool,
    pub has_failed: bool,
    pub has_changed: bool,
    pub size: [i32; 2],
    hides_caret: bool,
    wants_key_events: bool,
    text_size: [i32; 2],
    is_shown_in_first: bool,
    pub follows_window: bool,
    pub room: [i32; 2],
    pub turned: i32,
}

#[derive(Clone, Copy, Default)]
pub struct FakeClient {
    pub is_used: bool,
    pub is_ready: bool,
    pub size: [usize; 2],
    pub process: i32,
    pub second: [i32; 2],
    pub has_alpha: bool,
    pub draws_own_frame: bool,
    pub holds_pointer: bool,
}

pub struct Machine {
    pub rng: Rng,
    pub fold: RefCell<Fold>,
    pub now: u64,
    pub programs: [Program; PROGRAMS],
    pub clients: [FakeClient; CLIENTS],
    pub pointer: Pointer,
    pub moved: [i32; 2],
    pub client_movement: [i32; 2],
    pub client_keys: Vec<(u8, bool)>,
    pub wheel: i32,
    pub clicks_left: u32,
    pub keys: Vec<u8>,
    pub key_events: Vec<u16>,
    pub client_changes: Vec<(usize, Change)>,
    pub client_wish: Option<Wish>,
    pub asked_sizes: Vec<([i32; 2], bool)>,
    pub shown_parts: Vec<Rect>,
    pub files_changed: u32,
    pub page: Option<String>,
    started: Vec<usize>,
    picture: Vec<u32>,
    display: Vec<u32>,
    shown: Vec<u32>,
    wallpaper: Vec<u32>,
    is_wallpaper_new: bool,
    installed_read: usize,
}

impl Machine {
    pub fn new(seed: u64, picture: Vec<u32>) -> Self {
        Self {
            rng: Rng::new(seed),
            fold: RefCell::default(),
            now: 5000,
            programs: Default::default(),
            clients: Default::default(),
            client_movement: [0, 0],
            client_keys: Vec::new(),
            pointer: Pointer { x: 300, y: 200, buttons: 0 },
            moved: [0, 0],
            wheel: 0,
            clicks_left: 0,
            keys: Vec::new(),
            key_events: Vec::new(),
            client_changes: Vec::new(),
            client_wish: None,
            asked_sizes: Vec::new(),
            shown_parts: Vec::new(),
            files_changed: 0,
            page: None,
            started: Vec::new(),
            picture,
            display: std::vec![0; WIDTH * HEIGHT],
            shown: std::vec![0; WIDTH * HEIGHT],
            wallpaper: wallpaper::draw([WIDTH, HEIGHT]).unwrap(),
            is_wallpaper_new: false,
            installed_read: 0,
        }
    }

    pub fn fold_display(&self) {
        self.fold.borrow_mut().words(&self.display);
    }

    pub fn note(&self, what: &str, numbers: [i64; 3]) {
        let mut fold = self.fold.borrow_mut();
        fold.bytes(what.as_bytes());
        numbers.into_iter().for_each(|number| fold.number(number));
    }

    fn note_for(&self, what: &str, program: usize, [a, b]: [i32; 2]) {
        self.note(what, [program as i64, a.into(), b.into()]);
    }

    fn note_text(&self, what: &str, text: &[u8]) {
        let mut fold = self.fold.borrow_mut();
        fold.bytes(what.as_bytes());
        fold.bytes(text);
    }

    fn sum_of(&self, text: &[u8]) -> u32 {
        text.iter().fold(self.files_changed, |sum, &byte| sum.wrapping_mul(31).wrapping_add(byte.into()))
    }

    pub fn start_program(&mut self) {
        let Some(index) = self.programs.iter().position(|program| !program.is_used) else { return };
        let rng = &mut self.rng;
        let mut program = Program { is_used: true, is_alive: true, text_size: [80, 25], ..Program::default() };
        if rng.below(3) == 0 {
            program.size = [40 + rng.below(500) as i32, 30 + rng.below(400) as i32];
        }
        program.hides_caret = rng.below(2) == 1;
        program.wants_key_events = rng.below(2) == 1;
        program.is_shown_in_first = rng.below(8) == 0;
        self.programs[index] = program;
        self.started.push(index);
    }

    fn read(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.note_text("read", path);
        let sum = self.sum_of(path);
        (!sum.is_multiple_of(7)).then(|| std::vec![sum as u8; sum as usize % 5000])
    }

    pub fn decode(&self, path: &[u8]) -> Option<(Vec<u8>, [usize; 2])> {
        let data = self.read(path).filter(|data| !data.len().is_multiple_of(5))?;
        let size = [1 + data.len() % 60, 1 + data.len() % 47];
        let rgba = (0..size[0] * size[1] * 4).map(|index| (index * 7) as u8).map(|byte| byte.wrapping_add(data[0]));
        Some((rgba.collect(), size))
    }
}

impl Programs for Machine {
    type Program = usize;
    const MOST_PROGRAMS: usize = PROGRAMS;

    fn start(&mut self, name: &str, argument: Option<&[u8]>) -> bool {
        self.note_text("start", name.as_bytes());
        if let Some(argument) = argument {
            self.note_text("with", argument);
        }
        self.start_program();
        true
    }

    fn next_new_program(&mut self) -> Option<usize> {
        self.started.pop()
    }

    fn next_page(&mut self) -> Option<Path> {
        self.page.take().map(|page| Path::new(page.as_bytes()))
    }

    fn ended_program(&self, place: usize) -> Option<usize> {
        (self.programs[place].is_used && !self.programs[place].is_alive).then_some(place)
    }

    fn is_alive(&self, program: usize) -> bool {
        self.programs[program].is_alive
    }

    fn clean_up(&mut self, program: usize) -> bool {
        if self.now.is_multiple_of(3) {
            return false;
        }
        self.note_for("end", program, [0, 0]);
        self.programs[program].is_used = false;
        self.programs[program].is_alive = false;
        true
    }

    fn explain_failure(&mut self, program: usize) -> bool {
        self.programs[program].has_failed
    }

    fn stop(&mut self, program: usize) {
        self.note_for("stop", program, [0, 0]);
        self.programs[program].is_alive = false;
    }

    fn process(&self, program: usize) -> i32 {
        100 + program as i32
    }

    fn name(&self, program: usize) -> Line {
        Line::new([&b"shell"[..], b"gcalc", b"/usr/bin/vim", b"unknown"][program % 4])
    }

    fn title(&self, program: usize) -> Line {
        Line::new(["shell", "a program with a long title", "x", "calc"][program].as_bytes())
    }

    fn shown_in(&self, program: usize) -> Option<usize> {
        self.programs[program].is_shown_in_first.then_some(0)
    }

    fn take_change(&mut self, program: usize) -> bool {
        core::mem::take(&mut self.programs[program].has_changed)
    }

    fn picture_size(&self, program: usize) -> Option<[i32; 2]> {
        Some(self.programs[program].size).filter(|size| size[0] > 0)
    }

    fn follows_window(&self, program: usize) -> bool {
        self.programs[program].follows_window
    }

    fn set_room(&mut self, program: usize, size: [i32; 2]) {
        self.programs[program].room = size;
    }

    fn turn_wheel(&mut self, program: usize, turns: i32) {
        self.programs[program].turned += turns;
    }

    fn draw_picture(&self, program: usize, surface: &mut Surface, x: i32, y: i32, scale: i32) {
        let size = self.programs[program].size.map(|size| size as usize);
        surface.copy_picture(x, y, &self.picture, size, scale as usize);
    }

    fn text_size(&self, program: usize) -> [i32; 2] {
        self.programs[program].text_size
    }

    fn set_text_size(&mut self, program: usize, size: [i32; 2]) {
        self.note_for("grid", program, size);
        self.programs[program].text_size = size;
    }

    fn draw_text(&self, program: usize, surface: &mut Surface, x: i32, y: i32, is_focused: bool) {
        let [columns, lines] = self.programs[program].text_size;
        surface.fill(Rect::new(x, y, columns * 8, lines * 16), 0x101010 * (program as u32 + 1));
        let color = if is_focused { 0xFFFFFF } else { 0x808080 };
        surface.text(x + 3, y + 3, self.title(program).get(), color, 2);
    }

    fn has_caret(&self, program: usize) -> bool {
        !self.programs[program].hides_caret
    }

    fn turn_wheel_in_text(&mut self, program: usize, turns: i32, place: [i32; 2]) {
        self.programs[program].has_changed = true;
        self.note("wheel in text", [turns.into(), place[0].into(), place[1].into()]);
    }

    fn report_mouse(&mut self, program: usize, button: u8, place: [i32; 2], is_pressed: bool) -> bool {
        let is_wanted = self.programs[program].hides_caret;
        if is_wanted {
            self.note(
                "mouse in text",
                [i64::from(button) * 2 + i64::from(is_pressed), place[0].into(), place[1].into()],
            );
        }
        is_wanted
    }

    fn take_changed_rows(&mut self, _: usize) -> Option<[i32; 2]> {
        Some([0, 200])
    }

    fn press(&mut self, program: usize, key: u8) {
        self.note_for("key", program, [key.into(), 0]);
    }

    fn wants_key_events(&self, program: usize) -> bool {
        self.programs[program].wants_key_events
    }

    fn send_key_event(&mut self, program: usize, event: u16) {
        self.note_for("raw key", program, [event.into(), 0]);
    }

    fn point(&mut self, _: usize, place: Option<[i32; 2]>, buttons: u32) {
        let [x, y] = place.unwrap_or([-1, -1]).map(i64::from);
        self.note("pointer", [x, y, buttons.into()]);
    }

    fn move_pointer(&mut self, program: usize, moved: [i32; 2]) {
        self.note_for("moved", program, moved);
    }

    fn paste(&mut self, program: usize) {
        self.note_for("paste", program, [0, 0]);
    }

    fn select(&mut self, program: usize, row: i32, column: i32) {
        self.note_for("select", program, [row, column]);
    }

    fn select_to(&mut self, program: usize, row: i32, column: i32) {
        self.note_for("extend", program, [row, column]);
    }

    fn select_word(&mut self, program: usize, row: i32, column: i32) {
        self.note_for("select word", program, [row, column]);
    }

    fn copy_selection(&mut self, program: usize) {
        self.note_for("copy", program, [0, 0]);
    }

    fn end_selection(&mut self, program: usize) {
        self.note_for("deselect", program, [0, 0]);
    }

    fn scroll_to(&mut self, program: usize, part: i32, of: i32) {
        self.note_for("scroll", program, [part, of]);
    }
}

impl Clients for Machine {
    const MOST_CLIENTS: usize = CLIENTS;

    fn client(&self, index: usize) -> Option<Client> {
        let FakeClient { is_used, is_ready, size, process, draws_own_frame, .. } = self.clients[index];
        let size = size.map(|size| size as i32);
        is_used.then_some(Client { process, has_window: is_ready, size, draws_own_frame })
    }

    fn client_app(&self, index: usize) -> Line {
        Line::new([&b"firefox"[..], b"org.example.unknown"][index % 2])
    }

    fn client_title(&self, index: usize) -> Line {
        Line::new([b"browser" as &[u8], b"a client"][index])
    }

    fn draw_client(&self, index: usize, surface: &mut Surface, x: i32, y: i32) -> bool {
        let FakeClient { is_used, size, second, has_alpha, .. } = self.clients[index];
        if is_used {
            let layer = Layer { pixels: &self.picture, size, row: PICTURE, has_alpha: false };
            surface.draw_layer(x, y, &layer);
            let size = size.map(|size| size / 2);
            let layer = Layer { pixels: &self.picture[100..], size, row: PICTURE, has_alpha };
            surface.draw_layer(x + second[0], y + second[1], &layer);
        }
        is_used
    }

    fn take_client_change(&mut self, index: usize) -> Option<Change> {
        let place = self.client_changes.iter().position(|(client, _)| *client == index)?;
        Some(self.client_changes.swap_remove(place).1)
    }

    fn take_client_wish(&mut self, _: usize) -> Option<Wish> {
        self.client_wish.take()
    }

    fn resize_client(&mut self, index: usize, size: [i32; 2], is_filled: bool) {
        self.note_for("resize", index, size);
        self.asked_sizes.push((size, is_filled));
    }

    fn close_client(&mut self, index: usize) {
        self.note_for("close", index, [0, 0]);
    }

    fn focus_client(&mut self, index: usize) {
        self.note_for("focus", index, [0, 0]);
    }

    fn set_client_under_pointer(&mut self, index: Option<usize>) {
        self.note("pointer over", [index.map_or(-1, |index| index as i64), 0, 0]);
    }

    fn pointer_left_client(&mut self) {
        self.note("pointer left", [0; 3]);
    }

    fn pointer_moved_in_client(&mut self, x: i32, y: i32) {
        self.note("motion", [x.into(), y.into(), 0]);
    }

    fn holds_pointer(&self, client: usize) -> bool {
        self.clients[client].holds_pointer
    }

    fn move_client_by(&mut self, movement: [i32; 2]) {
        self.client_movement = movement;
    }

    fn press_button_in_client(&mut self, x: i32, y: i32, button: u32, is_pressed: bool) {
        let button = 0x110 + i64::from(button >> 1);
        self.note("button", [x.into(), y.into(), button * 2 + i64::from(is_pressed)]);
    }

    fn turn_wheel_in_client(&mut self, x: i32, y: i32, down: i32) {
        self.note("wheel", [x, y, down].map(i64::from));
    }

    fn press_key_in_client(&mut self, code: u8, is_pressed: bool) {
        self.client_keys.push((code, is_pressed));
        self.note("client key", [code.into(), is_pressed.into(), 0]);
    }
}

impl Files for Machine {
    fn list(&mut self, directory: &[u8]) -> Vec<Entry> {
        let sum = self.sum_of(directory);
        let count = if sum % 11 == 3 { 0 } else { sum % 40 };
        let entry = |index: u32| {
            let mixed = (sum + index).wrapping_mul(2_654_435_761);
            Entry {
                name: Path::new(NAMES[mixed as usize % NAMES.len()].as_bytes()),
                bytes: (mixed >> (index % 32)).into(),
                date: if mixed.is_multiple_of(5) { 0 } else { (mixed >> 16) as u16 },
                time: mixed as u16,
            }
        };
        (0..count).map(entry).collect()
    }

    fn copy_file(&mut self, from: &[u8], to: &[u8]) -> bool {
        let Some(data) = self.read(from) else { return false };
        self.note_text("write", to);
        self.fold.borrow_mut().bytes(&data);
        self.files_changed += 1;
        !data.len().is_multiple_of(9)
    }

    fn remove(&mut self, path: &[u8]) {
        self.note_text("remove", path);
        self.files_changed += 1;
    }

    fn rename(&mut self, path: &[u8], name: &[u8]) {
        self.note_text("rename", path);
        self.note_text("to", name);
        self.files_changed += 1;
    }

    fn make_directory(&mut self, path: &[u8]) {
        self.note_text("directory", path);
        self.files_changed += 1;
    }
}

impl Apps for Machine {
    fn next_installed(&mut self) -> Option<(Installed, Option<Picture>)> {
        const FILES: [(&[u8], &[u8]); 3] = [
            (b"firefox", b"[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\n"),
            (b"vim", b"[Desktop Entry]\nType=Application\nName=Vim\nExec=vim %F\nTerminal=true\n"),
            (b"hidden", b"[Desktop Entry]\nType=Application\nName=Hidden\nExec=hidden\nNoDisplay=true\n"),
        ];
        let (id, text) = FILES.get(self.installed_read)?;
        self.installed_read += 1;
        let picture = Picture::new(&[200, 100, 50, 255].repeat(20 * 20), [20, 20]);
        entry::parse(id, text).map(|installed| (installed, picture))
    }

    fn run(&mut self, installed: &Installed) {
        self.note_text("run", installed.command.get());
    }
}

impl System for Machine {
    const CURSOR_SIZE: [i32; 2] = [12, 19];

    fn ms(&self) -> u64 {
        self.now
    }

    fn cycles(&self) -> u64 {
        self.now
    }

    fn date(&self) -> Date {
        let second = (self.now / 1000) as i32;
        Date {
            year: 2026,
            month: 1 + second / 86400 % 12,
            day: 1 + second / 3600 % 28,
            hour: second / 3600 % 24,
            minute: second / 60 % 60,
            second: second % 60,
        }
    }

    fn status(&self) -> Status {
        let volume = (self.now / 2000 % 3 * 40) as u8;
        Status { has_wifi: Some(!self.now.is_multiple_of(3)), volume: Some(volume), battery: Some((volume, true)) }
    }

    fn machine(&self) -> system::Machine {
        system::Machine {
            memory_bytes: 1000 << 20,
            free_memory_bytes: (self.now % 1000) << 20,
            tasks: (self.now % 30) as usize,
            address: [10, 0, 2, self.now as u8],
            gateway: [10, 0, 2, 2],
        }
    }

    fn disk(&self) -> Disk {
        let bytes = if self.now.is_multiple_of(7) { 0 } else { 900 << 20 };
        Disk { bytes, free_bytes: (self.now % 900) << 20 }
    }

    fn log(&self, _: fmt::Arguments) {}

    fn beep(&mut self) {
        self.note("beep", [1800, 30, 0]);
    }

    fn power_off(&mut self) {
        self.note("power off", [0; 3]);
    }

    fn restart(&mut self) {
        self.note("restart", [0; 3]);
    }

    fn next_key(&mut self) -> Option<Key> {
        self.keys.pop().map(|character| Key { character, has_events: false })
    }

    fn next_key_event(&mut self) -> Option<u16> {
        self.key_events.pop()
    }

    fn pointer(&self) -> Pointer {
        self.pointer
    }

    fn take_pointer_movement(&mut self) -> [i32; 2] {
        core::mem::take(&mut self.moved)
    }

    fn take_wheel_turns(&mut self) -> i32 {
        core::mem::take(&mut self.wheel)
    }

    fn show(&mut self, picture: &[u32]) {
        Surface::new(&mut self.display, [WIDTH, HEIGHT], WIDTH).unwrap().copy_changes(picture, &mut self.shown);
        assert!(self.display == picture, "the display differs from the picture");
    }

    fn show_part(&mut self, picture: &[u32], part: Rect) {
        for pixels in [&mut self.display, &mut self.shown] {
            Surface::new(pixels, [WIDTH, HEIGHT], WIDTH).unwrap().copy_part(picture, part);
        }
        self.shown_parts.push(part);
    }

    fn save_screen(&mut self, name: &[u8]) -> bool {
        self.note_text("save", name);
        !self.now.is_multiple_of(4)
    }

    fn draw_cursor(&self, surface: &mut Surface, x: i32, y: i32) {
        surface.fill(Rect::new(x, y, 9, 13), 0xABCDEF);
    }

    fn copy_wallpaper(&self, scene: &mut Surface, part: Rect) {
        scene.copy_part(&self.wallpaper, part);
    }

    fn set_wallpaper(&mut self, path: &[u8]) -> bool {
        let Some((rgba, size)) = self.decode(path) else { return false };
        self.wallpaper = wallpaper::stretched(&rgba, size, [WIDTH, HEIGHT]).unwrap();
        self.is_wallpaper_new = true;
        true
    }

    fn take_wallpaper_change(&mut self) -> bool {
        core::mem::take(&mut self.is_wallpaper_new)
    }
}
