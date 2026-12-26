use crate::objects::Area;

const FAR: i32 = 1 << 24;
const FLIP: u32 = 1 << 2;
const SLIDE: u32 = 1 << 0;
const RESIZE: u32 = 1 << 4;

#[derive(Clone, Copy, Default)]
pub struct Positioner {
    pub size: [i32; 2],
    pub anchor_area: Area,
    pub anchor: u32,
    pub gravity: u32,
    pub adjustment: u32,
    pub offset: [i32; 2],
}

fn sides(edges: u32) -> [i32; 2] {
    match edges {
        1 => [0, -1],
        2 => [0, 1],
        3 => [-1, 0],
        4 => [1, 0],
        5 => [-1, -1],
        6 => [-1, 1],
        7 => [1, -1],
        8 => [1, 1],
        _ => [0, 0],
    }
}

#[derive(Clone, Copy)]
struct Axis {
    start: i32,
    len: i32,
    anchor: i32,
    gravity: i32,
    offset: i32,
    size: i32,
}

impl Axis {
    fn place(self) -> i32 {
        let anchor = self.start + self.len * (self.anchor + 1) / 2;
        anchor + self.size * (self.gravity - 1) / 2 + self.offset
    }

    fn flipped(self) -> Self {
        Self { anchor: -self.anchor, gravity: -self.gravity, offset: -self.offset, ..self }
    }

    fn fit(self, adjustment: u32, [first, end]: [i32; 2]) -> [i32; 2] {
        let fits = |place: i32| place >= first && place + self.size <= end;
        let (place, flipped) = (self.place(), self.flipped().place());
        if fits(place) {
            return [place, self.size];
        }
        if adjustment & FLIP != 0 && fits(flipped) {
            return [flipped, self.size];
        }
        if adjustment & SLIDE != 0 {
            return [place.min(end - self.size).max(first), self.size];
        }
        if adjustment & RESIZE != 0 {
            let start = place.min(end - 1).max(first);
            return [start, (place + self.size).min(end).max(start + 1) - start];
        }
        [place, self.size]
    }
}

impl Positioner {
    pub fn place_in(&self, room: Area) -> Area {
        let Area { x, y, width, height } = self.anchor_area;
        let (anchor, gravity) = (sides(self.anchor), sides(self.gravity));
        let axis = |index: usize, start: i32, len: i32| Axis {
            start: start.clamp(-FAR, FAR),
            len: len.clamp(0, FAR),
            anchor: anchor[index],
            gravity: gravity[index],
            offset: self.offset[index].clamp(-FAR, FAR),
            size: self.size[index].clamp(1, FAR),
        };
        let ends = |start: i32, len: i32| {
            let start = start.clamp(-FAR, FAR);
            [start, start + len.clamp(0, FAR)]
        };
        let [x, width] = axis(0, x, width).fit(self.adjustment, ends(room.x, room.width));
        let [y, height] = axis(1, y, height).fit(self.adjustment >> 1, ends(room.y, room.height));
        Area { x, y, width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Area = Area { x: 0, y: 0, width: 200, height: 100 };
    const BOTTOM_LEFT: u32 = 6;
    const BOTTOM_RIGHT: u32 = 8;
    const TOP_RIGHT: u32 = 7;

    fn place(anchor_area: [i32; 4], edges: [u32; 2], size: [i32; 2], adjustment: u32) -> [i32; 4] {
        let [x, y, width, height] = anchor_area;
        let [anchor, gravity] = edges;
        let anchor_area = Area { x, y, width, height };
        let place = Positioner { size, anchor_area, anchor, gravity, adjustment, offset: [0, 0] }.place_in(ROOM);
        [place.x, place.y, place.width, place.height]
    }

    #[test]
    fn any_numbers_give_a_place() {
        let numbers = [i32::MIN, -1, 0, 1, i32::MAX];
        for (index, &number) in numbers.iter().cycle().take(500).enumerate() {
            let other = numbers[index / 5 % 5];
            let area = Area { x: number, y: other, width: other, height: number };
            let positioner = Positioner {
                size: [number, other],
                anchor_area: area,
                anchor: index as u32 % 10,
                gravity: index as u32 / 10 % 10,
                adjustment: index as u32,
                offset: [other, number],
            };
            assert!([ROOM, area, Area::EMPTY].iter().all(|&room| positioner.place_in(room).width > 0));
        }
    }

    #[test]
    fn a_menu_opens_below_its_button() {
        assert_eq!(place([10, 5, 30, 10], [BOTTOM_LEFT, BOTTOM_RIGHT], [50, 40], 0), [10, 15, 50, 40]);
        assert_eq!(place([10, 5, 30, 10], [0, 0], [10, 10], 0), [20, 5, 10, 10]);
    }

    #[test]
    fn a_menu_stays_in_its_window() {
        let near_the_end = [180, 80, 10, 10];
        let below = [BOTTOM_LEFT, BOTTOM_RIGHT];
        assert_eq!(place(near_the_end, below, [50, 40], (FLIP | SLIDE) << 1 | SLIDE), [150, 40, 50, 40]);
        assert_eq!(place(near_the_end, below, [50, 40], RESIZE | RESIZE << 1), [180, 90, 20, 10]);
        assert_eq!(place([10, 5, 30, 10], [TOP_RIGHT, TOP_RIGHT], [50, 300], SLIDE << 1), [40, 0, 50, 300]);
        assert_eq!(place(near_the_end, below, [50, 40], 0), [180, 90, 50, 40]);
    }
}
