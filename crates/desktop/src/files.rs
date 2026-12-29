use alloc::vec::Vec;
use core::cmp::Ordering;

use draw::Surface;
use font::letters::{SMALL as SMALL_LETTERS, STRONG, USUAL};

use crate::icons::{self, Icons, SMALL, ending};
use crate::keys::{BACKSPACE, DOWN, ESCAPE, RUBOUT, UP};
use crate::paint::{Area, Paint, color};
use crate::system::{Entry, System};
use crate::text::{Line, Path, Text};

const LONGEST_TYPED: usize = 12;
const REFRESH_MS: u64 = 1000;
const ROW: i32 = 30;
const HEAD: i32 = 64;
const FOOT: i32 = 24;
const UP_BUTTON: i32 = 30;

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

    /// The first click selects, so that a double click opens.
    pub fn click(&mut self, folder: &mut Folder, area: Area, place: [i32; 2], system: &mut impl System) {
        if up_button(area).has(place) {
            return self.open(folder, folder.parent(), system);
        }
        let from_first = place[1] - (area.y + HEAD);
        let count = self.list(folder.shown_path(), system).len();
        let row = folder.first_shown(rows_in(area)) + (from_first.max(0) / ROW) as usize;
        if from_first < 0 || row >= count || row >= folder.first_shown(rows_in(area)) + rows_in(area) {
            return;
        }
        if core::mem::replace(&mut folder.selected, row) == row {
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

    pub fn draw(
        &mut self,
        folder: &Folder,
        area: Area,
        surface: &mut Surface,
        system: &mut impl System,
        icons: &Icons,
    ) {
        let order = self.order.name();
        let entries = self.list(folder.shown_path(), system);
        draw_head(surface, folder, area, entries.get(folder.selected), order);
        let rows = rows_in(area);
        let shown = entries.iter().enumerate().skip(folder.first_shown(rows)).take(rows);
        for ((index, entry), row) in shown.zip(0..) {
            let row = Area::new(area.x, area.y + HEAD + row * ROW, area.width, ROW - 2);
            if index == folder.selected {
                surface.tile(row, 8, color::SELECTED);
            }
            draw_entry(surface, entry, row, icons);
        }
        let bytes: u64 = entries.iter().map(|entry| entry.bytes).sum();
        let count = Line::join(&[Line::format(format_args!("{} items, ", entries.len())).get(), size(bytes).get()]);
        let y = area.bottom() - FOOT + 8;
        surface.note(area.x + 4, y, count.get(), color::DIM_TEXT);
        const KEYS: &[u8] = b"N new   R rename   D delete   C X V copy   W wallpaper   O sort";
        let left = area.x + 4 + SMALL_LETTERS.width(count.get()) + 24;
        let start = area.right() - SMALL_LETTERS.width(KEYS) - 4;
        if start >= left {
            surface.note(start, y, KEYS, color::DIM_TEXT);
        }
    }
}

fn rows_in(area: Area) -> usize {
    ((area.height - HEAD - FOOT) / ROW).max(1) as usize
}

fn up_button(area: Area) -> Area {
    Area::new(area.x, area.y, UP_BUTTON, UP_BUTTON)
}

fn columns(area: Area) -> [i32; 2] {
    const DATE: i32 = 110;
    const SIZE: i32 = 90;
    [area.right() - DATE - SIZE, area.right() - DATE]
}

fn draw_head(surface: &mut Surface, folder: &Folder, area: Area, selected: Option<&Entry>, order: &str) {
    let button = up_button(area);
    surface.highlight(button, 8);
    for step in 0..5 {
        surface.bar(button.x + 14 - step, button.y + 11 + step, 2 + 2 * step, 1, color::TEXT);
    }
    surface.bar(button.x + 14, button.y + 14, 2, 7, color::TEXT);
    let (line, color) = folder.first_line(selected);
    let left = button.right() + 12;
    surface.write_within([left, area.y + 7], area.right() - left, line.get(), color, &STRONG);
    let [size, date] = columns(area);
    for (x, name) in [(area.x + 38, "Name"), (size, "Size"), (date, "Changed")] {
        let is_order = matches!((name, order), ("Name", "name") | ("Size", "size") | ("Changed", "date"));
        let color = if is_order { color::ACCENT } else { color::DIM_TEXT };
        surface.note(x, area.y + UP_BUTTON + 12, name.as_bytes(), color);
    }
    surface.bar(area.x, area.y + HEAD - 4, area.width, 1, color::LINE);
}

fn size(bytes: u64) -> Line {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return Line::format(format_args!("{bytes} B"));
    }
    let (mut tenths, mut unit) = (bytes.saturating_mul(10) / 1024, 0);
    while tenths >= 10_000 && unit + 1 < UNITS.len() {
        (tenths, unit) = (tenths / 1024, unit + 1);
    }
    match tenths {
        ..100 => Line::format(format_args!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])),
        _ => Line::format(format_args!("{} {}", tenths / 10, UNITS[unit])),
    }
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

fn draw_entry(surface: &mut Surface, entry: &Entry, row: Area, icons: &Icons) {
    let name = entry.name.get();
    let (text, [size_at, date_at]) = (row.y + 6, columns(row));
    icons.draw(surface, icons::of_file(name), row.x + 9, row.y + (row.height - SMALL as i32) / 2, SMALL);
    let left = row.x + 38;
    surface.write_within([left, text], size_at - left - 10, without_slash(name), color::TEXT, &USUAL);
    let size = if is_directory(name) { Line::new(b"Folder") } else { size(entry.bytes) };
    surface.label(size_at, text, size.get(), color::DIM_TEXT);
    if entry.date != 0 {
        let [year, month, day] = [1980 + (entry.date >> 9), entry.date >> 5 & 15, entry.date & 31];
        let date = Line::format(format_args!("{year:04}-{month:02}-{day:02}"));
        surface.label(date_at, text, date.get(), color::DIM_TEXT);
    }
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

    fn first_line(&self, selected: Option<&Entry>) -> (Text<300>, u32) {
        if let Some((what, text)) = &self.typing {
            let what: &[u8] = match what {
                Typing::NewName => b"New name: ",
                Typing::NewFolder => b"New folder: ",
            };
            return (Text::join(&[what, text.get(), b"_"]), color::ACCENT);
        }
        if let Some(entry) = selected.filter(|_| self.asks_before_removing) {
            return (Text::join(&[b"Delete ", entry.name.get(), b"?  Y yes, any other key no"]), color::RED);
        }
        (Text::new(self.shown_path()), color::TEXT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        let sizes = [0, 999, 1000, 10 << 10, 1500 << 10, 5 << 30, u64::MAX].map(|bytes| size(bytes).get().to_vec());
        assert_eq!(sizes[..6], [&b"0 B"[..], b"999 B", b"0.9 KB", b"10 KB", b"1.4 MB", b"5.0 GB"]);
        assert!(sizes[6].ends_with(b"TB"));
    }
}
