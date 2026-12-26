use crate::objects::Area;

const MOST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Window,
    Part(Area),
}

pub struct Changes {
    parts: [Area; MOST],
    count: usize,
    has_window: bool,
}

impl Changes {
    pub const NONE: Self = Self { parts: [Area::EMPTY; MOST], count: 0, has_window: false };

    pub fn is_empty(&self) -> bool {
        self.count == 0 && !self.has_window
    }

    pub fn add_window(&mut self) {
        (self.count, self.has_window) = (0, true);
    }

    pub fn add(&mut self, mut area: Area) {
        if self.has_window || area.is_empty() {
            return;
        }
        let touches = |area: Area| move |part: &Area| !part.and(area).is_empty();
        while let Some(index) = self.parts[..self.count].iter().position(touches(area)) {
            self.count -= 1;
            area = area.around(self.parts[index]);
            self.parts[index] = self.parts[self.count];
        }
        if self.count == MOST {
            area = self.parts.iter().fold(area, |whole, &part| whole.around(part));
            self.count = 0;
        }
        self.parts[self.count] = area;
        self.count += 1;
    }

    pub fn take(&mut self) -> Option<Change> {
        if core::mem::take(&mut self.has_window) {
            return Some(Change::Window);
        }
        self.count = self.count.checked_sub(1)?;
        Some(Change::Part(self.parts[self.count]))
    }
}

#[cfg(test)]
mod tests {
    use std::vec::Vec;

    use super::*;

    fn part(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area { x, y, width, height }
    }

    fn taken(changes: &mut Changes) -> Vec<Change> {
        core::iter::from_fn(|| changes.take()).collect()
    }

    #[test]
    fn parts_that_overlap_become_one() {
        let mut changes = Changes::NONE;
        let parts = [part(0, 0, 10, 10), part(20, 0, 10, 10), part(5, 5, 20, 2), part(0, 50, 0, 9)];
        parts.into_iter().for_each(|area| changes.add(area));
        assert_eq!(taken(&mut changes), [Change::Part(part(0, 0, 30, 10))]);
        assert!(changes.is_empty());
    }

    #[test]
    fn many_parts_become_one_around_them() {
        let mut changes = Changes::NONE;
        (0..=MOST as i32).for_each(|index| changes.add(part(index * 20, index * 20, 10, 10)));
        assert_eq!(taken(&mut changes), [Change::Part(part(0, 0, 170, 170))]);
        changes.add(part(0, 0, 10, 10));
        changes.add_window();
        changes.add(part(0, 0, 10, 10));
        assert_eq!(taken(&mut changes), [Change::Window]);
    }
}
