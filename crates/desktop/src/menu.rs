use draw::Surface;
use font::letters::USUAL;

use crate::apps::{Catalog, GROUPS, Group, Item, MOST_PINNED, Opens};
use crate::icons::{Icon, LARGE, MIDDLE, SMALL};
use crate::keys;
use crate::layout::{BAR, Layout};
use crate::paint::{Area, Paint, color};
use crate::text::Text;

const COLUMNS: usize = 3;
const PADDING: i32 = 16;
const GAP: i32 = 10;
const SEARCH: i32 = 38;
const PINNED: i32 = 86;
const ROW: i32 = 34;
const GROUPS_WIDTH: i32 = 128;
const FOOT: i32 = 40;
const RADIUS: i32 = 18;

const FOOT_ITEMS: [(&str, Icon, Opens, i32); 3] = [
    ("System Info", Icon::Information, Opens::Machine, 122),
    ("Restart", Icon::Restart, Opens::Restart, 96),
    ("Shut down", Icon::PowerOff, Opens::PowerOff, 116),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Pinned(usize),
    Group(usize),
    Item(usize),
    Foot(usize),
}

pub struct Menu {
    search: Text<24>,
    group: usize,
    place: Place,
    first_row: usize,
}

pub enum Answer {
    Opens(Opens),
    Closes,
    Stays,
}

struct Frame {
    area: Area,
    rows: usize,
}

fn groups(catalog: &Catalog) -> impl Iterator<Item = (Group, &'static str)> + Clone {
    GROUPS.into_iter().filter(|&(group, _)| group != Group::Installed || catalog.has_installed())
}

impl Frame {
    fn new(layout: &Layout) -> Self {
        const MOST_ROWS: i32 = 8;
        const LEAST_ROWS: i32 = 3;
        const WIDTH: i32 = 720;
        const FIXED: i32 = 2 * PADDING + SEARCH + PINNED + 3 * GAP + FOOT;
        let room = layout.room();
        let above_dock = layout.dock(1).y - BAR - 2 * GAP;
        let rows = ((above_dock - FIXED) / ROW).clamp(LEAST_ROWS, MOST_ROWS);
        let height = FIXED + rows * ROW;
        let area = Area { height: above_dock.max(height), y: BAR + GAP, ..room };
        Self { area: area.in_the_middle_of([WIDTH.min(room.width - 2 * GAP), height]), rows: rows as usize }
    }

    fn inside(&self) -> Area {
        self.area.grown(-PADDING)
    }

    fn search(&self) -> Area {
        Area { height: SEARCH, ..self.inside() }
    }

    fn pinned(&self, index: usize) -> Area {
        let Area { x, y, width, .. } = self.inside();
        let width = width / MOST_PINNED as i32;
        Area::new(x + index as i32 * width, y + SEARCH + GAP, width, PINNED)
    }

    fn list(&self, is_searching: bool) -> Area {
        let Area { x, y, width, .. } = self.inside();
        let y = y + SEARCH + GAP;
        if is_searching {
            return Area::new(x, y, width, (self.rows_when(true) as i32) * ROW);
        }
        let left = GROUPS_WIDTH + GAP;
        Area::new(x + left, y + PINNED + GAP, width - left, self.rows as i32 * ROW)
    }

    fn rows_when(&self, is_searching: bool) -> usize {
        self.rows + if is_searching { ((PINNED + GAP) / ROW) as usize } else { 0 }
    }

    fn group(&self, index: usize) -> Area {
        let Area { x, y, .. } = self.inside();
        Area::new(x, y + SEARCH + PINNED + 2 * GAP + index as i32 * ROW, GROUPS_WIDTH, ROW - 2)
    }

    fn foot(&self, index: usize) -> Area {
        let inside = self.inside();
        let y = inside.bottom() - FOOT + GAP;
        let width = FOOT_ITEMS[index].3;
        let from_right: i32 = FOOT_ITEMS[index.max(1)..].iter().map(|item| item.3).sum();
        let x = if index == 0 { inside.x } else { inside.right() - from_right };
        Area::new(x, y, width, FOOT - GAP + 4)
    }
}

impl Menu {
    pub fn new() -> Self {
        Self { search: Text::EMPTY, group: 0, place: Place::Pinned(0), first_row: 0 }
    }

    pub fn area(layout: &Layout) -> Area {
        Frame::new(layout).area
    }

    #[cfg(test)]
    pub fn place(&self) -> Place {
        self.place
    }

    fn is_searching(&self) -> bool {
        !self.search.is_empty()
    }

    fn with_items<T>(&self, catalog: &Catalog, run: impl FnOnce(&mut dyn Iterator<Item = Item<'_>>) -> T) -> T {
        if self.is_searching() {
            return run(&mut catalog.found(self.search.get()));
        }
        let group = groups(catalog).nth(self.group).map_or(Group::Tools, |(group, _)| group);
        run(&mut catalog.in_group(group))
    }

    fn count(&self, catalog: &Catalog) -> usize {
        self.with_items(catalog, |items| items.count())
    }

    fn opens(&self, catalog: &Catalog) -> Option<Opens> {
        match self.place {
            Place::Pinned(index) => catalog.pinned().nth(index).map(|item| item.opens),
            Place::Item(index) => self.with_items(catalog, |items| items.nth(index).map(|item| item.opens)),
            Place::Foot(index) => Some(FOOT_ITEMS[index].2),
            Place::Group(_) => None,
        }
    }

    fn item_area(&self, frame: &Frame, index: usize) -> Option<Area> {
        let list = frame.list(self.is_searching());
        let row = (index / COLUMNS).checked_sub(self.first_row)?;
        let width = list.width / COLUMNS as i32;
        let area = Area::new(list.x + (index % COLUMNS) as i32 * width, list.y + row as i32 * ROW, width - 4, ROW - 2);
        (row < frame.rows_when(self.is_searching())).then_some(area)
    }

    fn at(&self, layout: &Layout, catalog: &Catalog, place: [i32; 2]) -> Option<Place> {
        let frame = Frame::new(layout);
        let has = |area: Area| area.has(place);
        let foot = (0..FOOT_ITEMS.len()).find(|&index| has(frame.foot(index))).map(Place::Foot);
        let item = || {
            let found = (0..self.count(catalog)).find(|&index| self.item_area(&frame, index).is_some_and(has));
            found.map(Place::Item)
        };
        let beside = || {
            let pinned = (0..catalog.pinned().count()).find(|&index| has(frame.pinned(index))).map(Place::Pinned);
            pinned.or_else(|| (0..groups(catalog).count()).find(|&index| has(frame.group(index))).map(Place::Group))
        };
        foot.or_else(item).or_else(|| if self.is_searching() { None } else { beside() })
    }

    pub fn hover(&mut self, layout: &Layout, catalog: &Catalog, place: [i32; 2]) -> bool {
        let Some(found) = self.at(layout, catalog, place) else { return false };
        core::mem::replace(&mut self.place, found) != found
    }

    pub fn click(&mut self, layout: &Layout, catalog: &Catalog, place: [i32; 2]) -> Answer {
        if !Self::area(layout).has(place) {
            return Answer::Closes;
        }
        let Some(found) = self.at(layout, catalog, place) else { return Answer::Stays };
        self.place = found;
        if let Place::Group(group) = found {
            (self.group, self.first_row) = (group, 0);
        }
        self.opens(catalog).map_or(Answer::Stays, Answer::Opens)
    }

    pub fn turn_wheel(&mut self, layout: &Layout, catalog: &Catalog, turns: i32) {
        let rows = self.count(catalog).div_ceil(COLUMNS);
        let last = rows.saturating_sub(Frame::new(layout).rows_when(self.is_searching()));
        self.first_row = (self.first_row as i32 - turns).clamp(0, last as i32) as usize;
    }

    fn step(&self, catalog: &Catalog, key: u8) -> Place {
        let (count, groups) = (self.count(catalog), groups(catalog).count());
        match (self.place, key) {
            (Place::Pinned(index), keys::LEFT) => Place::Pinned(index.saturating_sub(1)),
            (Place::Pinned(index), keys::RIGHT) => Place::Pinned((index + 1).min(catalog.pinned().count() - 1)),
            (Place::Pinned(_), keys::DOWN) => Place::Group(self.group),
            (Place::Group(0), keys::UP) => Place::Pinned(0),
            (Place::Group(index), keys::UP) => Place::Group(index - 1),
            (Place::Group(index), keys::DOWN) if index + 1 == groups => Place::Foot(0),
            (Place::Group(index), keys::DOWN) => Place::Group(index + 1),
            (Place::Group(_), keys::RIGHT) if count > 0 => Place::Item(self.first_row * COLUMNS),
            (Place::Item(index), keys::LEFT) if index % COLUMNS == 0 && !self.is_searching() => {
                Place::Group(self.group)
            }
            (Place::Item(index), keys::LEFT) => Place::Item(index.saturating_sub(1)),
            (Place::Item(index), keys::RIGHT) if index + 1 < count => Place::Item(index + 1),
            (Place::Item(index), keys::UP) if index >= COLUMNS => Place::Item(index - COLUMNS),
            (Place::Item(_), keys::UP) if !self.is_searching() => Place::Pinned(0),
            (Place::Item(index), keys::DOWN) if index + COLUMNS < count => Place::Item(index + COLUMNS),
            (Place::Item(_), keys::DOWN) => Place::Foot(0),
            (Place::Foot(index), keys::LEFT) => Place::Foot(index.saturating_sub(1)),
            (Place::Foot(index), keys::RIGHT) => Place::Foot((index + 1).min(FOOT_ITEMS.len() - 1)),
            (Place::Foot(_), keys::UP) if self.is_searching() && count > 0 => Place::Item(0),
            (Place::Foot(_), keys::UP) if !self.is_searching() => Place::Group(groups - 1),
            (place, _) => place,
        }
    }

    fn go_to(&mut self, layout: &Layout, place: Place) {
        self.place = place;
        match place {
            Place::Group(group) if group != self.group => (self.group, self.first_row) = (group, 0),
            Place::Item(index) => {
                let (row, rows) = (index / COLUMNS, Frame::new(layout).rows_when(self.is_searching()));
                self.first_row = self.first_row.clamp((row + 1).saturating_sub(rows), row);
            }
            _ => {}
        }
    }

    pub fn press(&mut self, layout: &Layout, catalog: &Catalog, key: u8) -> Answer {
        match key {
            keys::ESCAPE if self.is_searching() => self.search = Text::EMPTY,
            keys::ESCAPE => return Answer::Closes,
            b'\n' | b'\r' => return self.opens(catalog).map_or(Answer::Stays, Answer::Opens),
            keys::UP | keys::DOWN | keys::LEFT | keys::RIGHT => {
                self.go_to(layout, self.step(catalog, key));
                return Answer::Stays;
            }
            keys::BACKSPACE | keys::RUBOUT => self.search.remove_last(),
            b' '..keys::RUBOUT if self.is_searching() || key != b' ' => self.search.add(&[key]),
            _ => return Answer::Stays,
        }
        self.first_row = 0;
        self.place = if self.is_searching() { Place::Item(0) } else { Place::Pinned(0) };
        Answer::Stays
    }

    pub fn draw(&self, surface: &mut Surface, layout: &Layout, catalog: &Catalog) {
        let frame = Frame::new(layout);
        surface.pane(frame.area, RADIUS);
        self.draw_search(surface, frame.search(), catalog);
        if !self.is_searching() {
            self.draw_pinned(surface, &frame, catalog);
            self.draw_groups(surface, &frame, catalog);
        }
        self.draw_items(surface, &frame, catalog);
        self.draw_foot(surface, &frame, catalog);
    }

    fn draw_search(&self, surface: &mut Surface, area: Area, catalog: &Catalog) {
        surface.highlight(area, 12);
        catalog.icons().draw(surface, Icon::Search, area.x + 13, area.y + 10, SMALL);
        let (x, y) = (area.x + 42, area.y + 11);
        if !self.is_searching() {
            return surface.label(x, y, b"Type to search", color::DIM_TEXT);
        }
        surface.label(x, y, self.search.get(), color::TEXT);
        surface.bar(x + USUAL.width(self.search.get()) + 1, y, 1, USUAL.height(), color::ACCENT);
    }

    fn draw_pinned(&self, surface: &mut Surface, frame: &Frame, catalog: &Catalog) {
        for (index, item) in catalog.pinned().enumerate() {
            let area = frame.pinned(index);
            if self.place == Place::Pinned(index) {
                surface.highlight(Area { x: area.x + 3, width: area.width - 6, ..area }, 12);
            }
            catalog.draw(surface, item.shown, [area.x + (area.width - LARGE as i32) / 2, area.y + 10], LARGE);
            let (name, _) = USUAL.fitting(item.name, area.width - 8);
            surface.label(area.x + (area.width - USUAL.width(name)) / 2, area.y + 61, name, color::TEXT);
        }
    }

    fn draw_groups(&self, surface: &mut Surface, frame: &Frame, catalog: &Catalog) {
        for (index, (_, name)) in groups(catalog).enumerate() {
            let area = frame.group(index);
            let is_shown = index == self.group;
            if is_shown {
                surface.tile(area, 9, color::SELECTED);
            } else if self.place == Place::Group(index) {
                surface.highlight(area, 9);
            }
            let color = if is_shown { color::TEXT } else { color::DIM_TEXT };
            surface.label(area.x + 12, area.y + 8, name.as_bytes(), color);
        }
    }

    fn draw_items(&self, surface: &mut Surface, frame: &Frame, catalog: &Catalog) {
        let is_searching = self.is_searching();
        let (first, shown) = (self.first_row * COLUMNS, frame.rows_when(is_searching) * COLUMNS);
        self.with_items(catalog, |items| {
            for (index, item) in items.enumerate().skip(first).take(shown) {
                let Some(area) = self.item_area(frame, index) else { continue };
                if self.place == Place::Item(index) {
                    surface.highlight(area, 9);
                }
                catalog.draw(surface, item.shown, [area.x + 7, area.y + (area.height - MIDDLE as i32) / 2], MIDDLE);
                let left = MIDDLE as i32 + 17;
                surface.write_within(
                    [area.x + left, area.y + 8],
                    area.width - left - 6,
                    item.name,
                    color::TEXT,
                    &USUAL,
                );
            }
        });
        let (count, list) = (self.count(catalog), frame.list(is_searching));
        if count == 0 {
            surface.label(list.x + 8, list.y + 10, b"Nothing has this name", color::DIM_TEXT);
        }
        let rows = count.div_ceil(COLUMNS) as i32;
        let height = list.height * list.height / (rows.max(1) * ROW);
        if height < list.height {
            let y = list.y + list.height * self.first_row as i32 / rows;
            surface.tile(Area::new(list.right() + 4, y, 4, height), 2, color::LINE);
        }
    }

    fn draw_foot(&self, surface: &mut Surface, frame: &Frame, catalog: &Catalog) {
        let inside = frame.inside();
        surface.bar(inside.x, inside.bottom() - FOOT + 2, inside.width, 1, color::LINE);
        for (index, (name, icon, _, _)) in FOOT_ITEMS.into_iter().enumerate() {
            let area = frame.foot(index);
            if self.place == Place::Foot(index) {
                surface.highlight(area, 9);
            }
            catalog.icons().draw(surface, icon, area.x + 9, area.y + (area.height - SMALL as i32) / 2, SMALL);
            surface.label(area.x + 34, area.y + (area.height - USUAL.height()) / 2, name.as_bytes(), color::DIM_TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    const LAYOUT: Layout = Layout { width: 1366, height: 768 };

    fn chosen(keys: &[u8]) -> Option<Opens> {
        let (mut menu, catalog) = (Menu::new(), Catalog::new());
        keys.iter().find_map(|&key| match menu.press(&LAYOUT, &catalog, key) {
            Answer::Opens(opens) => Some(opens),
            _ => None,
        })
    }

    #[test]
    fn the_first_thing_is_the_browser() {
        assert_eq!(chosen(b"\n"), Some(Opens::Program("webview")));
        assert_eq!(chosen(&[keys::RIGHT, b'\n']), Some(Opens::Program("shell")));
    }

    #[test]
    fn typing_finds_a_program() {
        assert_eq!(chosen(b"tetr\n"), Some(Opens::Program("tetris")));
        assert_eq!(chosen(&[b'x', keys::BACKSPACE, b'\n']), Some(Opens::Program("webview")));
        assert_eq!(chosen(b"no such thing\n"), None);
    }

    #[test]
    fn everything_can_be_reached_with_the_arrows() {
        let catalog = Catalog::new();
        let mut seen = Vec::from([(0, Menu::new().place)]);
        let mut open = Vec::from([Vec::new()]);
        while let Some(path) = open.pop() {
            for key in [keys::UP, keys::DOWN, keys::LEFT, keys::RIGHT] {
                let path: Vec<u8> = path.iter().copied().chain([key]).collect();
                let mut menu = Menu::new();
                path.iter().for_each(|&key| _ = menu.press(&LAYOUT, &catalog, key));
                if !seen.contains(&(menu.group, menu.place)) {
                    seen.push((menu.group, menu.place));
                    open.push(path);
                }
            }
        }
        let has = |place| seen.iter().any(|&(_, seen)| seen == place);
        assert!((0..catalog.pinned().count()).all(|index| has(Place::Pinned(index))));
        assert!((0..FOOT_ITEMS.len()).all(|index| has(Place::Foot(index))));
        for (index, (group, _)) in groups(&catalog).enumerate() {
            let count = catalog.in_group(group).count();
            assert!((0..count).all(|item| seen.contains(&(index, Place::Item(item)))));
        }
    }

    #[test]
    fn a_click_hits_what_is_drawn_there() {
        let (mut menu, catalog) = (Menu::new(), Catalog::new());
        let frame = Frame::new(&LAYOUT);
        let middle = |area: Area| [area.x + area.width / 2, area.y + area.height / 2];
        assert!(matches!(menu.click(&LAYOUT, &catalog, middle(frame.group(2))), Answer::Stays));
        let first = menu.item_area(&frame, 0).unwrap();
        assert!(matches!(menu.click(&LAYOUT, &catalog, middle(first)), Answer::Opens(Opens::Program("2048"))));
        assert!(matches!(menu.click(&LAYOUT, &catalog, [2, 700]), Answer::Closes));
        for (width, height) in [(900, 600), (2560, 1440)] {
            let layout = Layout { width, height };
            assert!(layout.room().holds(Menu::area(&layout)));
        }
    }
}
