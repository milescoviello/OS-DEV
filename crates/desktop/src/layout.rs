use crate::paint::Area;

pub const BAR: i32 = 32;
const DOCK: i32 = 66;
const DOCK_MARGIN: i32 = 10;
const DOCK_PADDING: i32 = 10;
pub const DOCK_ITEM: i32 = 52;
const DOCK_GAP: i32 = 6;
const SNAP_EDGE: i32 = 12;
const WORKSPACE: i32 = 26;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Half {
    Left,
    Right,
    Both,
}

pub struct Layout {
    pub width: i32,
    pub height: i32,
}

impl Layout {
    pub const DOCK_REACH: i32 = 30;

    pub fn screen(&self) -> Area {
        Area::new(0, 0, self.width, self.height)
    }

    pub fn bar(&self) -> Area {
        Area::new(0, 0, self.width, BAR)
    }

    pub fn room(&self) -> Area {
        Area::new(0, BAR, self.width, self.height - BAR)
    }

    pub fn start_label(&self) -> Area {
        Area::new(6, 3, 78, BAR - 6)
    }

    pub fn workspace(&self, index: usize) -> Area {
        Area::new(self.start_label().right() + 8 + index as i32 * WORKSPACE, 5, WORKSPACE - 2, BAR - 10)
    }

    pub fn clock(&self) -> Area {
        self.bar().in_the_middle_of([190, BAR - 6])
    }

    pub fn status(&self) -> Area {
        let left = self.clock().right() + 8;
        Area::new(left, 0, self.width - left, BAR)
    }

    fn dock_items(&self) -> i32 {
        ((self.width - 2 * (DOCK_MARGIN + DOCK_PADDING) + DOCK_GAP) / (DOCK_ITEM + DOCK_GAP)).max(1)
    }

    pub fn dock(&self, items: usize) -> Area {
        let items = (items as i32).min(self.dock_items());
        let width = items * (DOCK_ITEM + DOCK_GAP) - DOCK_GAP + 2 * DOCK_PADDING;
        Area::new((self.width - width) / 2, self.height - DOCK - DOCK_MARGIN, width, DOCK)
    }

    pub fn dock_item(&self, index: usize, items: usize) -> Option<Area> {
        let (dock, index) = (self.dock(items), index as i32);
        let x = dock.x + DOCK_PADDING + index * (DOCK_ITEM + DOCK_GAP);
        (index < self.dock_items()).then(|| Area::new(x, dock.y + (DOCK - DOCK_ITEM) / 2, DOCK_ITEM, DOCK_ITEM))
    }

    pub fn half_at(&self, [x, y]: [i32; 2]) -> Option<Half> {
        match (x, y) {
            (_, ..=SNAP_EDGE) => Some(Half::Both),
            (..=SNAP_EDGE, _) => Some(Half::Left),
            _ if x >= self.width - 1 - SNAP_EDGE => Some(Half::Right),
            _ => None,
        }
    }

    pub fn half(&self, half: Half) -> Area {
        let (room, middle) = (self.room(), self.width / 2);
        match half {
            Half::Left => Area { width: middle, ..room },
            Half::Right => Area { x: middle, width: self.width - middle, ..room },
            Half::Both => room,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dock_never_leaves_the_screen() {
        for width in [640, 900, 1366, 2560] {
            let layout = Layout { width, height: 768 };
            for items in 1..40 {
                let dock = layout.dock(items);
                assert!(layout.screen().holds(dock));
                let shown = (0..items).map_while(|index| layout.dock_item(index, items));
                assert!(shown.clone().all(|item| dock.holds(item)) && shown.count() >= items.min(9));
            }
        }
    }
}
