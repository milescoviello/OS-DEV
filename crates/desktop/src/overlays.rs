use crate::layout::{BAR, Layout};
use crate::menu::Menu;
use crate::paint::Area;

pub const ROW_HEIGHT: i32 = 30;
const PADDING: i32 = 6;

pub struct Switcher {
    pub selected: usize,
    pub closes_with_alt: bool,
}

pub struct Context {
    pub area: Area,
    pub window: Option<usize>,
}

#[derive(Default)]
pub struct Overlays {
    pub menu: Option<Menu>,
    pub shows_help: bool,
    pub switcher: Option<Switcher>,
    pub context: Option<Context>,
}

impl Context {
    pub fn new(layout: &Layout, window: Option<usize>, [x, y]: [i32; 2]) -> Self {
        let (width, rows) = if window.is_some() { (150, 5) } else { (180, 3) };
        let area = Area::new(x, y, width, rows * ROW_HEIGHT + 2 * PADDING);
        Self { area: area.moved_inside([0, BAR], [layout.width, layout.height]), window }
    }

    pub fn row(&self, index: usize) -> Area {
        let Area { x, y, width, .. } = self.area;
        Area::new(x + PADDING, y + PADDING + index as i32 * ROW_HEIGHT, width - 2 * PADDING, ROW_HEIGHT)
    }

    pub fn row_at(&self, place: [i32; 2]) -> Option<usize> {
        let rows = ((self.area.height - 2 * PADDING) / ROW_HEIGHT) as usize;
        (0..rows).find(|&row| self.row(row).has(place))
    }
}

impl Overlays {
    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn is_any_open(&self) -> bool {
        self.menu.is_some() || self.shows_help || self.switcher.is_some() || self.context.is_some()
    }
}
