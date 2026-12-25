use crate::layout::Layout;
use crate::paint::Area;

pub const ROW_HEIGHT: i32 = 22;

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
    pub menu: Option<usize>,
    pub shows_help: bool,
    pub switcher: Option<Switcher>,
    pub context: Option<Context>,
}

impl Context {
    pub fn new(layout: &Layout, window: Option<usize>, [x, y]: [i32; 2]) -> Self {
        let (width, rows) = if window.is_some() { (128, 5) } else { (160, 3) };
        let area = Area::new(x, y, width, rows * ROW_HEIGHT + 4);
        Self { area: area.moved_inside(0, [layout.width, layout.taskbar_top()]), window }
    }

    pub fn row_at(&self, [x, y]: [i32; 2]) -> Option<usize> {
        let row = (y - self.area.y - 2) / ROW_HEIGHT;
        let rows = (self.area.height - 4) / ROW_HEIGHT;
        let is_beside = !(self.area.x..self.area.right()).contains(&x);
        (!is_beside && (0..rows).contains(&row)).then_some(row as usize)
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
