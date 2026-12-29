use alloc::vec::Vec;

use draw::Surface;
use font::letters::USUAL;

use crate::Desktop;
use crate::apps::{Catalog, Opens, Shown};
use crate::icons::{Icon, LARGE};
use crate::menu::Menu;
use crate::paint::{Area, Paint, color};
use crate::system::System;
use crate::text::Line;
use crate::windows::{Content, Window};

const RADIUS: i32 = 20;
const LABEL: i32 = 30;

pub struct Docked {
    shown: Shown,
    name: Line,
    opens: Option<Opens>,
    windows: usize,
    is_in_front: bool,
}

impl<S: System> Desktop<S> {
    pub fn app_of(&self, window: &Window<S::Program>) -> Option<Opens> {
        match window.content {
            Content::Files(_) => Some(Opens::Files),
            Content::Machine => Some(Opens::Machine),
            Content::Welcome => Some(Opens::Welcome),
            Content::About => Some(Opens::About),
            Content::Program(_) if window.app.is_some() => window.app,
            Content::Program(program) => {
                let name = self.system.name(program);
                Catalog::program_called(name.get()).or_else(|| self.catalog.installed_called(name.get()))
            }
            Content::Client(client) => self.catalog.installed_called(self.system.client_app(client).get()),
        }
    }

    pub fn shown_for(&self, window: &Window<S::Program>) -> Shown {
        let item = self.app_of(window).and_then(|opens| self.catalog.item(opens));
        item.map_or(Shown::Own(Icon::Program), |item| item.shown)
    }

    pub fn docked(&self) -> Vec<Docked> {
        let mut docked: Vec<Docked> = Vec::new();
        let most = 1 + crate::apps::MOST_PINNED + self.windows.len();
        if docked.try_reserve_exact(most).is_err() {
            return docked;
        }
        let new =
            |shown, name: &[u8], opens| Docked { shown, name: Line::new(name), opens, windows: 0, is_in_front: false };
        docked.push(new(Shown::Own(Icon::Apps), b"Apps", None));
        docked.extend(self.catalog.pinned().map(|item| new(item.shown, item.name, Some(item.opens))));
        let focused = self.windows.focused();
        for (index, window) in self.windows.list().iter().enumerate() {
            let opens = self.app_of(window);
            let known = docked.iter().position(|docked| opens.is_some() && docked.opens == opens);
            let place = known.unwrap_or_else(|| {
                let title = self.title(window);
                let name = opens.and_then(|opens| self.catalog.item(opens)).map_or(title.get(), |item| item.name);
                docked.push(new(self.shown_for(window), name, opens));
                docked.len() - 1
            });
            docked[place].windows += 1;
            docked[place].is_in_front |= focused == Some(index);
        }
        docked
    }

    fn is_of(&self, window: &Window<S::Program>, docked: &Docked) -> bool {
        let opens = self.app_of(window);
        if opens.is_some() { opens == docked.opens } else { self.title(window) == docked.name }
    }

    pub fn dock_area(&self) -> Area {
        self.layout.dock(self.docked().len())
    }

    pub fn dock_is_shown(&self) -> bool {
        let dock = self.dock_area();
        let is_covering = |window: &Window<S::Program>| !window.is_hidden && window.area.overlaps(dock);
        self.overlays.menu.is_some() || self.reveals_dock || !self.windows.list().iter().any(is_covering)
    }

    pub fn reveal_dock(&mut self, [x, y]: [i32; 2]) {
        const EDGE: i32 = 2;
        const NEAR: i32 = 10;
        let is_shown = self.dock_is_shown();
        let around = Area { height: self.layout.height, ..self.dock_area().grown(NEAR) };
        self.reveals_dock = y >= self.layout.height - EDGE || is_shown && around.has([x, y]);
        self.needs_drawing |= self.dock_is_shown() != is_shown;
    }

    pub fn docked_at(&self, place: [i32; 2]) -> Option<usize> {
        let count = self.docked().len();
        let has = |index: &usize| self.layout.dock_item(*index, count).is_some_and(|area| area.has(place));
        (0..count).find(has).filter(|_| self.dock_is_shown())
    }

    pub fn press_dock(&mut self, index: usize) {
        let docked = self.docked();
        let Some(chosen) = docked.get(index) else { return };
        if index == 0 {
            return self.overlays.menu = Some(Menu::new());
        }
        let mut own = (0..self.windows.len()).filter(|&index| self.is_of(&self.windows.list()[index], chosen));
        let place = if chosen.is_in_front && chosen.windows > 1 { own.next() } else { own.next_back() };
        match place {
            None => {
                if let Some(opens) = chosen.opens {
                    self.open(opens);
                }
            }
            Some(place) if chosen.is_in_front && chosen.windows == 1 => self.windows.hide(place),
            Some(place) => self.raise(place),
        }
    }

    pub fn dock_label_area(&self, index: usize) -> Option<Area> {
        let docked = self.docked();
        let item = self.layout.dock_item(index, docked.len())?;
        let width = USUAL.width(docked.get(index)?.name.get()) + 24;
        let area = Area::new(item.x + (item.width - width) / 2, item.y - LABEL - 14, width, LABEL);
        Some(area.moved_inside([4, 0], [self.layout.width - 4, self.layout.height]))
    }

    pub fn draw_dock(&self, surface: &mut Surface) {
        let docked = self.docked();
        surface.pane(self.layout.dock(docked.len()), RADIUS);
        for (index, item) in docked.iter().enumerate() {
            let Some(area) = self.layout.dock_item(index, docked.len()) else { break };
            let is_pressed = index == 0 && self.overlays.menu.is_some();
            if is_pressed || self.hover.is_dock(index) {
                surface.highlight(area, 14);
            }
            let inward = (area.width - LARGE as i32) / 2;
            self.catalog.draw(surface, item.shown, [area.x + inward, area.y + inward], LARGE);
            if item.windows > 0 {
                let (width, color) = if item.is_in_front { (18, color::ACCENT) } else { (6, color::DIM_TEXT) };
                surface.tile(Area::new(area.x + (area.width - width) / 2, area.bottom() + 1, width, 4), 2, color);
            }
        }
        if let Some(index) = self.hover.dock()
            && let (Some(area), Some(item)) = (self.dock_label_area(index), docked.get(index))
        {
            surface.pane(area, 10);
            surface.label(area.x + 12, area.y + 7, item.name.get(), color::TEXT);
        }
    }
}
