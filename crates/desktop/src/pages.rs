use draw::Surface;
use font::letters::USUAL;

use crate::layout::Layout;
use crate::paint::{Area, Paint, color};
use crate::system::{Disk, System};
use crate::text::Line;

const WELCOME: [(&str, &str); 6] = [
    ("Super or F9", "all programs: just type a name"),
    ("Super + B", "the browser"),
    ("Super + Enter", "a terminal"),
    ("Super + E", "files"),
    ("Super + arrows", "put the window left, right, large or away"),
    ("F1", "all keys"),
];

const ABOUT: [&str; 6] = [
    "An x86-64 system from scratch, in Rust.",
    "",
    "Kernel, memory, files, network and TLS",
    "A browser with its own JavaScript engine",
    "Linux programs: Firefox, compilers, shells",
    "Virtual machines and OpenGL",
];

const HELP: [(&str, &str); 20] = [
    ("Super, F9", "all programs"),
    ("Super + B", "browser"),
    ("Super + Enter", "terminal"),
    ("Super + E", "files"),
    ("Super + Up, F4", "large, or as before"),
    ("Super + Down, F3", "put away"),
    ("Super + Left, F5", "left half"),
    ("Super + Right, F6", "right half"),
    ("Alt + Tab, F7", "another window"),
    ("Alt + F4, F8", "close"),
    ("F2", "the window behind"),
    ("Super + 1 to 4", "another workspace"),
    ("Ctrl + Alt + arrows", "the next workspace"),
    ("with Shift", "takes the window along"),
    ("F12", "a picture of the screen"),
    ("Edge below", "the dock, when a window hides it"),
    ("Right click", "a menu for windows and the desktop"),
    ("Double click on a title", "large, or as before"),
    ("Drag in a terminal", "copies, the middle button pastes"),
    ("Escape", "closes this"),
];

fn draw_keys(surface: &mut Surface, [x, y]: [i32; 2], column: i32, row: i32, keys: &[(&str, &str)]) {
    for (&(key, meaning), y) in keys.iter().zip((y..).step_by(row as usize)) {
        surface.label(x, y, key.as_bytes(), color::ACCENT);
        surface.label(x + column, y, meaning.as_bytes(), color::TEXT);
    }
}

pub fn draw_welcome(surface: &mut Surface, area: Area) {
    let (x, y) = (area.x + 10, area.y + 10);
    surface.heading(x, y, b"Welcome to OS-DEV", color::TEXT);
    surface.label(x, y + 26, b"Programs are in the dock below, and behind its first button.", color::DIM_TEXT);
    draw_keys(surface, [x, y + 66], 150, 28, &WELCOME);
}

pub fn draw_about(surface: &mut Surface, area: Area) {
    let (x, y) = (area.x + 10, area.y + 10);
    surface.heading(x, y, b"OS-DEV", color::TEXT);
    for (line, y) in ABOUT.into_iter().zip((y + 30..).step_by(24)) {
        surface.label(x, y, line.as_bytes(), color::DIM_TEXT);
    }
}

pub fn draw_help(surface: &mut Surface, layout: &Layout) {
    const ROW: i32 = 27;
    const PADDING: i32 = 24;
    let height = HELP.len() as i32 * ROW + 2 * PADDING - 8;
    let area = layout.room().in_the_middle_of([500, height]);
    surface.pane(area, 18);
    draw_keys(surface, [area.x + PADDING, area.y + PADDING], 180, ROW, &HELP);
}

pub struct MachinePage {
    disk: Option<(u64, Disk)>,
}

fn percent(part: u64, of: u64) -> i32 {
    (part * 100).checked_div(of).unwrap_or(0) as i32
}

impl MachinePage {
    pub const fn new() -> Self {
        Self { disk: None }
    }

    fn disk(&mut self, system: &impl System) -> Disk {
        const REFRESH_MS: u64 = 5000;
        let now = system.ms() / 10 * 10;
        let known = self.disk.filter(|(ms, _)| now - ms <= REFRESH_MS);
        self.disk.insert(known.unwrap_or_else(|| (now, system.disk()))).1
    }

    pub fn draw(&mut self, surface: &mut Surface, area: Area, system: &impl System) {
        const MIB: u64 = 1 << 20;
        let (x, y, width) = (area.x + 10, area.y + 10, area.width - 20);
        let machine = system.machine();
        let mut usage = |y: i32, name: &[u8], used: u64, all: u64| {
            let text = Line::format(format_args!("{} of {} MB", used / MIB, all / MIB));
            surface.heading(x, y, name, color::TEXT);
            surface.label(x + width - USUAL.width(text.get()), y, text.get(), color::DIM_TEXT);
            surface.gauge(Area::new(x, y + 24, width, 8), percent(used, all));
        };
        usage(y, b"Memory", machine.memory_bytes.saturating_sub(machine.free_memory_bytes), machine.memory_bytes);
        let disk = self.disk(system);
        if disk.bytes > 0 {
            usage(y + 54, b"Disk", disk.bytes.saturating_sub(disk.free_bytes), disk.bytes);
        }
        let seconds = system.ms() / 1000;
        let ([a, b, c, d], [e, f, g, h]) = (machine.address, machine.gateway);
        let has_address = machine.address != [0; 4];
        let address = |text| if has_address { text } else { Line::new(b"none") };
        let facts = [
            ("Tasks", Line::format(format_args!("{}", machine.tasks))),
            ("Running for", Line::format(format_args!("{} h {} min", seconds / 3600, seconds / 60 % 60))),
            ("Address", address(Line::format(format_args!("{a}.{b}.{c}.{d}")))),
            ("Router", address(Line::format(format_args!("{e}.{f}.{g}.{h}")))),
        ];
        for ((name, text), y) in facts.into_iter().zip((y + 116..).step_by(28)) {
            surface.label(x, y, name.as_bytes(), color::DIM_TEXT);
            surface.label(x + 130, y, text.get(), color::TEXT);
        }
    }
}
