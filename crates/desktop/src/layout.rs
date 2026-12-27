use crate::paint::{Area, LETTER};

pub const TASKBAR: i32 = 34;
const HEIGHT: i32 = 24;
const CLOCK_LETTERS: i32 = 20;
pub const WORKSPACE_WIDTH: i32 = 16;
const WORKSPACES_WIDTH: i32 = crate::windows::WORKSPACES as i32 * WORKSPACE_WIDTH + 8;
const CHIP: i32 = 124;
const CHIP_GAP: i32 = 6;
const SNAP_EDGE: i32 = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Half {
    Left,
    Right,
    Both,
}

pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub status_letters: i32,
}

impl Layout {
    pub fn taskbar_top(&self) -> i32 {
        self.height - TASKBAR
    }

    fn on_taskbar(&self, x: i32, width: i32) -> Area {
        Area::new(x, self.taskbar_top() + 5, width, HEIGHT)
    }

    pub fn start_button(&self) -> Area {
        self.on_taskbar(8, 110)
    }

    pub fn clock(&self) -> Area {
        const WIDTH: i32 = CLOCK_LETTERS * LETTER + 26;
        self.on_taskbar(self.width - WIDTH - 8, WIDTH)
    }

    pub fn status(&self) -> Option<Area> {
        let width = self.status_letters * LETTER + 26;
        let area = self.on_taskbar(self.clock().x - width - 8, width);
        (self.status_letters > 0 && area.x > self.chips_start()).then_some(area)
    }

    fn end_of_chips(&self) -> i32 {
        self.status().unwrap_or(self.clock()).x - WORKSPACES_WIDTH - 8
    }

    fn chips_start(&self) -> i32 {
        self.start_button().right() + 10
    }

    pub fn workspaces(&self) -> Option<Area> {
        let x = self.end_of_chips();
        (x > self.chips_start()).then(|| self.on_taskbar(x, WORKSPACES_WIDTH))
    }

    pub fn chip(&self, index: usize) -> Option<Area> {
        let area = self.on_taskbar(self.chips_start() + index as i32 * (CHIP + CHIP_GAP), CHIP);
        (area.right() <= self.end_of_chips()).then_some(area)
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
        let (middle, height) = (self.width / 2, self.taskbar_top());
        match half {
            Half::Left => Area::new(0, 0, middle, height),
            Half::Right => Area::new(middle, 0, middle, height),
            Half::Both => Area::new(0, 0, self.width, height),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_has_a_place_only_when_there_is_something_to_say() {
        let layout = |width, status_letters| Layout { width, height: 768, status_letters };
        assert!(layout(1366, 0).status().is_none() && layout(500, 24).status().is_none());
        let with_status = layout(1366, 24);
        let (status, workspaces) = (with_status.status().unwrap(), with_status.workspaces().unwrap());
        assert!(workspaces.right() < status.x && status.right() < with_status.clock().x);
        let chips = |layout: &Layout| (0..20).map_while(|index| layout.chip(index)).count();
        assert!((3..chips(&layout(1366, 0))).contains(&chips(&with_status)));
    }
}
