use alloc::vec::Vec;
use core::cmp::Ordering;

use draw::Surface;

use crate::icons::{self, ending};
use crate::keys::{BACKSPACE, DOWN, ESCAPE, RUBOUT, UP};
use crate::paint::{Area, LETTER, Paint, color};
use crate::system::{Entry, System};
use crate::text::{Line, Path, Text};
use crate::windows::TITLE_HEIGHT;

const LONGEST_TYPED: usize = 12;
const REFRESH_MS: u64 = 1000;
const ROW: i32 = 18;

#[derive(Clone, Copy)]
enum Typing {
    NewName,
    NewFolder,
}

#[derive(Clone)]
pub struct Folder {
    path: Path,
    selected: usize,
    asks_before_removing: bool,
    typing: Option<(Typing, Text<LONGEST_TYPED>)>,
}

#[derive(Clone, Copy)]
enum Order {
    Name,
    Size,
    Date,
}

struct Listed {
    path: Path,
    ms: u64,
    entries: Vec<Entry>,
}

struct Copied {
    path: Path,
    is_moved: bool,
}

pub struct Files {
    listed: Option<Listed>,
    order: Order,
    copied: Option<Copied>,
}

fn is_directory(name: &[u8]) -> bool {
    name.ends_with(b"/")
}

fn has_ending(name: &[u8], endings: &[&str]) -> bool {
    ending(name).is_some_and(|ending| endings.iter().any(|known| ending.eq_ignore_ascii_case(known.as_bytes())))
}

pub fn is_picture(name: &[u8]) -> bool {
    has_ending(name, &["PNG", "BMP", "JPG", "JPEG", "GIF", "SVG"])
}

fn is_text(name: &[u8]) -> bool {
    has_ending(name, &["TXT", "MD", "C", "H", "SH", "LOG", "CFG", "INI", "JS", "ASM", "JSON"])
}

fn without_slash(name: &[u8]) -> &[u8] {
    name.strip_suffix(b"/").unwrap_or(name)
}

impl Order {
    fn compare(self, a: &Entry, b: &Entry) -> Ordering {
        let (a_name, b_name) = (a.name.get(), b.name.get());
        is_directory(b_name).cmp(&is_directory(a_name)).then_with(|| match self {
            Self::Name => a_name.cmp(b_name),
            Self::Size => b.bytes.cmp(&a.bytes),
            Self::Date => (b.date, b.time).cmp(&(a.date, a.time)),
        })
    }

    fn next(self) -> Self {
        match self {
            Self::Name => Self::Size,
            Self::Size => Self::Date,
            Self::Date => Self::Name,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Size => "size",
            Self::Date => "date",
        }
    }
}

impl Files {
    pub const fn new() -> Self {
        Self { listed: None, order: Order::Name, copied: None }
    }

    pub fn list(&mut self, path: &[u8], system: &mut impl System) -> &[Entry] {
        let now = system.ms();
        let is_new = |listed: &Listed| listed.path.get() == path && now - listed.ms < REFRESH_MS;
        let listed = self.listed.take().filter(is_new).unwrap_or_else(|| {
            let mut entries = system.list(path);
            entries.sort_by(|a, b| self.order.compare(a, b));
            Listed { path: Path::new(path), ms: now, entries }
        });
        &self.listed.insert(listed).entries
    }

    fn list_again(&mut self, folder: &mut Folder, system: &mut impl System) {
        self.listed = None;
        folder.select_near(folder.selected, self.list(folder.shown_path(), system).len());
    }

    pub fn press(&mut self, folder: &mut Folder, key: u8, system: &mut impl System) {
        if folder.typing.is_some() {
            return self.type_name(folder, key, system);
        }
        match key {
            BACKSPACE => return self.open(folder, folder.parent(), system),
            b'n' => {
                folder.typing = Some((Typing::NewFolder, Text::EMPTY));
                return folder.asks_before_removing = false;
            }
            b'v' if self.copied.is_some() => return self.paste(folder, system),
            _ => {}
        }
        let entries = self.list(folder.shown_path(), system);
        let count = entries.len();
        let nearest = folder.selected.min(count.saturating_sub(1));
        let Some(&entry) = entries.get(nearest) else { return folder.asks_before_removing = false };
        folder.selected = nearest;
        let name = entry.name.get();
        if core::mem::take(&mut folder.asks_before_removing) {
            if matches!(key, b'd' | b'y' | RUBOUT) {
                system.remove(folder.path_of(without_slash(name)).get());
                self.list_again(folder, system);
            }
            return;
        }
        match key {
            UP => folder.selected = folder.selected.saturating_sub(1),
            DOWN => folder.select_near(folder.selected + 1, count),
            b'd' | RUBOUT => folder.asks_before_removing = true,
            b'w' if is_picture(name) => {
                system.set_wallpaper(folder.path_of(name).get());
            }
            b'c' | b'x' if !is_directory(name) => {
                self.copied = Some(Copied { path: folder.path_of(name), is_moved: key == b'x' });
            }
            b'r' => {
                let name = &name[..name.len().min(LONGEST_TYPED)];
                folder.typing = Some((Typing::NewName, Text::new(without_slash(name))));
            }
            b'o' | b'O' => {
                self.order = self.order.next();
                folder.selected = 0;
            }
            b'\n' | b'\r' if is_directory(name) => self.open(folder, folder.path_of(without_slash(name)), system),
            b'\n' | b'\r' => open_file(folder.path_of(name), name, system),
            _ => {}
        }
    }

    pub fn click(&mut self, folder: &mut Folder, area: Area, y: i32, system: &mut impl System) {
        let from_first = y - (area.y + TITLE_HEIGHT + 46);
        let count = self.list(folder.shown_path(), system).len();
        let row = folder.first_shown(rows_in(area)) + (from_first.max(0) / ROW) as usize;
        if from_first >= 0 && row < count {
            folder.selected = row;
            self.press(folder, b'\n', system);
        }
    }

    fn open(&mut self, folder: &mut Folder, path: Path, system: &mut impl System) {
        folder.path = path;
        folder.selected = 0;
        folder.asks_before_removing = false;
        self.list_again(folder, system);
    }

    fn paste(&mut self, folder: &mut Folder, system: &mut impl System) {
        let Some(Copied { path, is_moved }) = self.copied.take() else { return };
        let name = path.get().rsplit(|&byte| byte == b'/').next().unwrap_or_default();
        let to = folder.path_of(name);
        if to != path && system.copy_file(path.get(), to.get()) && is_moved {
            system.remove(path.get());
        }
        self.open(folder, folder.path, system);
    }

    fn type_name(&mut self, folder: &mut Folder, key: u8, system: &mut impl System) {
        let Some((what, text)) = &mut folder.typing else { return };
        match key {
            ESCAPE => folder.typing = None,
            BACKSPACE | RUBOUT => text.remove_last(),
            b' '..RUBOUT => text.add(&[key.to_ascii_uppercase()]),
            b'\n' | b'\r' => {
                let (what, text) = (*what, *text);
                folder.typing = None;
                let selected = self.list(folder.shown_path(), system).get(folder.selected).copied();
                match (what, selected) {
                    _ if text.is_empty() => {}
                    (Typing::NewFolder, _) => system.make_directory(folder.path_of(text.get()).get()),
                    (Typing::NewName, Some(entry)) => {
                        system.rename(folder.path_of(without_slash(entry.name.get())).get(), text.get());
                    }
                    (Typing::NewName, None) => {}
                }
                self.list_again(folder, system);
            }
            _ => {}
        }
    }

    pub fn draw(&mut self, folder: &Folder, area: Area, surface: &mut Surface, system: &mut impl System) {
        let order = self.order.name();
        let entries = self.list(folder.shown_path(), system);
        let (x, y) = (area.x + 8, area.y + TITLE_HEIGHT + 8);
        let (line, color) = folder.first_line(entries.get(folder.selected), order);
        surface.label(x, y, line.get(), color);
        let width = area.width - 14;
        surface.bar(x - 2, y + 17, width, 1, color::BORDER);
        surface.label(x, y + 20, b"NAME", color::DIM_TEXT);
        surface.label(x + 22 * LETTER, y + 20, b"SIZE / DATE", color::DIM_TEXT);
        surface.bar(x - 2, y + 36, width, 1, color::BORDER);
        let rows = rows_in(area);
        let shown = entries.iter().enumerate().skip(folder.first_shown(rows)).take(rows);
        for ((index, entry), row) in shown.zip(0..) {
            let y = y + 40 + row * ROW;
            if index == folder.selected {
                surface.bar(x - 2, y - 2, width, ROW, color::SELECTED);
            } else if row % 2 == 1 {
                surface.bar(x - 2, y - 2, width, ROW, color::TITLE);
            }
            draw_entry(surface, entry, x, y);
        }
        let bytes: u64 = entries.iter().map(|entry| u64::from(entry.bytes)).sum();
        let line = Line::format(format_args!("{} items, {} KB", entries.len(), bytes / 1024));
        surface.label(x, area.bottom() - 18, line.get(), color::DIM_TEXT);
    }
}

fn rows_in(area: Area) -> usize {
    ((area.height - TITLE_HEIGHT - 66) / ROW).max(1) as usize
}

fn open_file(path: Path, name: &[u8], system: &mut impl System) {
    if is_text(name) {
        system.start("editor", Some(path.get()));
    } else if is_picture(name) {
        system.start("imgview", Some(path.get()));
    } else {
        system.start("webview", Some(Text::<260>::join(&[b"file:", path.get()]).get()));
    }
}

fn draw_entry(surface: &mut Surface, entry: &Entry, x: i32, y: i32) {
    const LONGEST_NAME: usize = 26;
    const DETAILS: usize = 22;
    const LAST_FOR_DATE: usize = 36;
    let whole = entry.name.get();
    let name = &whole[..whole.len().min(LONGEST_NAME)];
    let column = (name.len() + 2).max(DETAILS);
    let (color, details) = if is_directory(whole) {
        icons::draw(surface, icons::Icon::Folder, x - 1, y);
        (color::AMBER, Line::new(b"(dir)"))
    } else {
        icons::draw_file(surface, whole, x - 1, y);
        let mut details = Line::format(format_args!("({}b)", entry.bytes));
        if entry.date != 0 && column + details.len() < LAST_FOR_DATE {
            let [year, month, day] = [1980 + (entry.date >> 9), entry.date >> 5 & 15, entry.date & 31];
            let date = Line::format(format_args!(" {year:04}-{month:02}-{day:02}"));
            details.add(date.get());
        }
        (icons::file_color(whole), details)
    };
    surface.label(x + 2 * LETTER, y, name, color);
    surface.label(x + column as i32 * LETTER, y, details.get(), color::DIM_TEXT);
}

impl Folder {
    pub const ROOT: Self = Self { path: Path::EMPTY, selected: 0, asks_before_removing: false, typing: None };

    fn shown_path(&self) -> &[u8] {
        if self.path.is_empty() { b"/" } else { self.path.get() }
    }

    fn path_of(&self, name: &[u8]) -> Path {
        let mut path = Path::new(self.shown_path());
        if !is_directory(path.get()) {
            path.add(b"/");
        }
        path.add(name);
        path
    }

    fn parent(&self) -> Path {
        let path = without_slash(self.path.get());
        let end = path.iter().rposition(|&byte| byte == b'/').unwrap_or(0);
        Path::new(&path[..end])
    }

    fn select_near(&mut self, index: usize, count: usize) {
        self.selected = index.min(count.saturating_sub(1));
    }

    fn first_shown(&self, rows: usize) -> usize {
        (self.selected + 1).saturating_sub(rows)
    }

    fn first_line(&self, selected: Option<&Entry>, order: &str) -> (Text<160>, u32) {
        if let Some((what, text)) = &self.typing {
            let what: &[u8] = match what {
                Typing::NewName => b"Rename to: ",
                Typing::NewFolder => b"New folder: ",
            };
            return (Text::join(&[what, text.get(), b"_"]), color::CYAN);
        }
        if let Some(entry) = selected.filter(|_| self.asks_before_removing) {
            const LONGEST: usize = 21;
            let name = entry.name.get();
            let name = &name[..name.len().min(LONGEST)];
            return (Text::join(&[b"Delete ", name, b"?  d/y=confirm  any key=cancel"]), color::RED);
        }
        const LONGEST: usize = 40;
        const KEYS: &[u8] = b"   Enter:open bksp:up  d:del r:ren n:new  c/x/v:copy/cut/paste  w:wall o:sort=";
        let path = self.shown_path();
        let path = &path[..path.len().min(LONGEST)];
        (Text::join(&[path, KEYS, order.as_bytes()]), color::TEXT)
    }
}
