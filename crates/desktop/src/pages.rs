use draw::Surface;

use crate::paint::{Area, LETTER, Paint, color};
use crate::system::{Disk, System};
use crate::text::Line;

const WELCOME: [&str; 13] = [
    "Welcome to OS-DEV!",
    "",
    "A from-scratch x86_64 OS: kernel, FAT32",
    "disk, desktop and apps, all hand-built.",
    "",
    "Open the Apps menu (F9) and try:",
    "- Browser: the real web over HTTPS + JS",
    "- Shell: scriptable (functions, loops, $())",
    "- Editor: undo/redo, find & replace",
    "- Clock, Calc, Images, Fireworks +",
    "",
    "Drag the title bar or corner to move.",
    "F9 = Apps menu     F1 = all shortcuts",
];

const ABOUT: [&str; 9] = [
    "OS-DEV",
    "",
    "x86_64, built from scratch",
    "",
    "kernel . memory . tasks",
    "FAT32 . TCP . TLS 1.3",
    "JS engine . web browser",
    "scriptable shell . editor",
    "calc . image viewer . games",
];

const HELP: [&str; 37] = [
    "F1    this help",
    "F2    switch window",
    "F3 / Super+Down  min",
    "F4 / Super+Up  maximize",
    "F5 / Super+Left  snap",
    "F6 / Super+Right snap",
    "F7 / Alt+Tab  switcher",
    "F8 / Alt+F4  close",
    "F9 / Super   Apps menu",
    "F12   screenshot to disk",
    "Ctrl+Alt+Left/Right  workspace",
    "Super+1..4  go to workspace",
    "+Shift  send window there",
    "",
    "MOUSE:",
    "Drag the title bar to move a window",
    "(double-click it, or drag to the top edge, to",
    "maximize; drag to a side edge to tile that half),",
    "drag the bottom-right corner to resize,",
    "click [x] to close, click a taskbar chip to",
    "raise (or restore) that window.",
    "Right-click a title bar for a menu (maximize,",
    "minimize, snap left/right, close).",
    "Right-click the desktop for a menu (show",
    "desktop, show all windows, change wallpaper).",
    "",
    "TIPS:",
    "Wheel scrolls the window under the cursor.",
    "In a terminal: drag (or double-click a word)",
    "to select + copy; middle-click pastes.",
    "In the browser: right-click a link to copy",
    "its URL; middle-click pastes into the bar.",
    "In Files: Enter opens, d deletes (press d/y",
    "again to confirm), r renames, n makes a new",
    "folder, w sets an image as wallpaper.",
    "",
    "Press Esc or F1 to close this help.",
];

pub fn draw_welcome(surface: &mut Surface, x: i32, y: i32, width: i32) {
    for ((index, line), y) in WELCOME.into_iter().enumerate().zip((y..).step_by(18)) {
        let name = line.starts_with("- ").then(|| line.split_once(':')).flatten();
        if let Some((name, rest)) = name {
            surface.label(x, y, name.as_bytes(), color::GREEN);
            surface.label(x + name.len() as i32 * LETTER, y, b":", color::GREEN);
            surface.label(x + (name.len() as i32 + 1) * LETTER, y, rest.as_bytes(), color::DIM_TEXT);
            continue;
        }
        let color = match index {
            0 => color::CYAN,
            _ if line.starts_with("F9") => color::DIM_TEXT,
            _ => color::TEXT,
        };
        surface.label(x, y, line.as_bytes(), color);
    }
    surface.bar(x, y + 16, width, 1, color::BORDER);
}

pub fn draw_about(surface: &mut Surface, x: i32, y: i32, width: i32) {
    for ((index, line), y) in ABOUT.into_iter().enumerate().zip((y..).step_by(16)) {
        let color = if matches!(index, 1..4) { color::TEXT } else { color::CYAN };
        surface.label(x, y, line.as_bytes(), color);
    }
    surface.bar(x, y + 14, width, 1, color::BORDER);
}

pub fn draw_panel(surface: &mut Surface, screen: [i32; 2], [width, height]: [i32; 2], title: &str) -> [i32; 2] {
    const TITLE: i32 = 26;
    let area = Area::new((screen[0] - width) / 2, (screen[1] - height) / 2, width, height);
    let Area { x, y, .. } = area;
    surface.bar(x, y, width, height, color::PANEL);
    surface.glowing_border(area, color::CYAN);
    surface.corners(area.grown(2), 10);
    surface.checkered(Area { height: TITLE, ..area }, [color::TITLE, color::TITLE_LIGHT]);
    surface.bar(x, y, width, 1, color::CYAN);
    surface.label(x + 12, y + 6, title.as_bytes(), color::TEXT);
    [x, y]
}

pub fn draw_help(surface: &mut Surface, screen: [i32; 2]) {
    const ROW: i32 = 18;
    let size = [380, HELP.len() as i32 * ROW + 40];
    let [x, y] = draw_panel(surface, screen, size, "Keyboard Shortcuts");
    for (line, row) in HELP.into_iter().zip(0..) {
        let color = if line.ends_with(':') { color::CYAN } else { color::TEXT };
        surface.label(x + 16, y + 34 + row * ROW, line.as_bytes(), color);
    }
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
        const MOST_BLOCKS: i32 = 20;
        const MIB: u64 = 1 << 20;
        let (x, y, width) = (area.x + 8, area.y + 34, area.width - 32);
        let mut write = |x, y, text: &[u8], color| surface.label(x, y, text, color);
        let machine = system.machine();
        let used = machine.memory_bytes.saturating_sub(machine.free_memory_bytes);
        let tasks = machine.tasks as i32;
        let blocks = tasks.min(MOST_BLOCKS);
        let usage = |used: u64, all: u64| Line::format(format_args!("{} / {} MiB used", used / MIB, all / MIB));
        let [a, b, c, d] = machine.address;
        let [e, f, g, h] = machine.gateway;

        write(x, y, b"Memory", color::CYAN);
        write(x, y + 38, usage(used, machine.memory_bytes).get(), color::TEXT);
        write(x, y + 64, b"Tasks", color::CYAN);
        write(x + 66 + blocks * 10, y + 64, Line::format(format_args!("{tasks}")).get(), color::TEXT);
        write(x, y + 90, Line::format(format_args!("Uptime {}s", system.ms() / 1000)).get(), color::TEXT);
        write(x, y + 116, b"Network", color::CYAN);
        let addresses = Line::format(format_args!("IP {a}.{b}.{c}.{d}  gw {e}.{f}.{g}.{h}"));
        write(x, y + 134, addresses.get(), color::TEXT);
        write(x, y + 160, b"Disk", color::CYAN);
        surface.gauge(Area::new(x, y + 18, width, 14), percent(used, machine.memory_bytes));
        for block in 0..blocks {
            surface.bar(x + 60 + block * 10, y + 64, 7, 11, color::MAGENTA);
        }
        let disk = self.disk(system);
        if disk.bytes == 0 {
            return surface.label(x, y + 178, b"no disk", color::DIM_TEXT);
        }
        let used = disk.bytes.saturating_sub(disk.free_bytes);
        surface.gauge(Area::new(x, y + 178, width, 14), percent(used, disk.bytes));
        surface.label(x, y + 198, usage(used, disk.bytes).get(), color::TEXT);
    }
}
