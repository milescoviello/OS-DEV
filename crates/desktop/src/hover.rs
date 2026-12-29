use crate::Desktop;
use crate::menu::Menu;
use crate::paint::Area;
use crate::system::System;
use crate::windows::{Button, Window};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hover {
    #[default]
    Nothing,
    Dock(usize),
    Button(usize, Button),
}

impl Hover {
    pub fn dock(self) -> Option<usize> {
        if let Self::Dock(index) = self { Some(index) } else { None }
    }

    pub fn is_dock(self, index: usize) -> bool {
        self == Self::Dock(index)
    }

    pub fn is_button(self, window: usize, button: Button) -> bool {
        self == Self::Button(window, button)
    }
}

impl<S: System> Desktop<S> {
    fn hover_at(&self, place: [i32; 2]) -> Hover {
        if let Some(index) = self.docked_at(place) {
            return Hover::Dock(index);
        }
        let window = self.windows.at(place).filter(|_| !self.overlays.is_any_open());
        let button = window.and_then(|index| Some((index, self.windows.list()[index].button_at(place)?)));
        button.map_or(Hover::Nothing, |(index, button)| Hover::Button(index, button))
    }

    fn note_hover(&mut self) {
        const LABEL: i32 = 64;
        match self.hover {
            Hover::Nothing => {}
            Hover::Dock(_) => {
                let dock = self.dock_area();
                let above = Area { y: dock.y - LABEL, height: dock.height + LABEL, ..dock };
                self.note_change(above.grown(LABEL).and(self.layout.screen()));
            }
            Hover::Button(index, _) => {
                if let Some(bar) = self.windows.list().get(index).map(Window::title_bar) {
                    self.note_change(bar);
                }
            }
        }
    }

    pub fn follow_pointer(&mut self, place: [i32; 2]) {
        self.reveal_dock(place);
        let hover = self.hover_at(place);
        if hover != self.hover {
            self.note_hover();
            self.hover = hover;
            self.note_hover();
        }
        let has_moved = self.mouse.has_moved();
        if let Some(menu) = self.overlays.menu.as_mut().filter(|_| has_moved)
            && menu.hover(&self.layout, &self.catalog, place)
        {
            self.note_change(Menu::area(&self.layout));
        }
    }
}
