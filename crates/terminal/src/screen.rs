use crate::{BLANK, Cell, Covered, MOST_COLUMNS, MOST_KEPT, MOST_LINES, Place, Terminal, USUAL_PEN};

fn new_cells() -> Option<alloc::vec::Vec<Cell>> {
    let mut cells = alloc::vec::Vec::new();
    cells.try_reserve_exact(MOST_LINES * MOST_COLUMNS).ok()?;
    cells.resize(MOST_LINES * MOST_COLUMNS, BLANK);
    Some(cells)
}

impl Terminal {
    /// Most processes write to the window of another one, so a screen takes no memory until something is written to it.
    pub(crate) fn prepare(&mut self) -> Option<()> {
        if self.cells.is_empty() {
            self.cells = new_cells()?;
        }
        Some(())
    }

    pub(crate) fn line(&self, y: usize) -> &[Cell] {
        let start = y * MOST_COLUMNS;
        self.cells.get(start..start + self.columns).unwrap_or_default()
    }

    pub(crate) fn line_mut(&mut self, y: usize) -> &mut [Cell] {
        let columns = self.columns;
        &mut self.cells[y * MOST_COLUMNS..][..columns]
    }

    fn copy_line(&mut self, from: usize, to: usize) {
        let start = from * MOST_COLUMNS;
        self.cells.copy_within(start..start + self.columns, to * MOST_COLUMNS);
    }

    pub(crate) fn bottom(&self) -> usize {
        self.region
            .map(|(_, bottom)| bottom)
            .filter(|bottom| (1..self.lines).contains(bottom))
            .unwrap_or(self.lines - 1)
    }

    pub(crate) fn top(&self) -> usize {
        self.region.map(|(top, _)| top).filter(|top| *top <= self.bottom()).unwrap_or(0)
    }

    pub(crate) fn stay_inside(&mut self) {
        self.at.x = self.at.x.min(self.columns - 1);
        self.at.y = self.at.y.min(self.lines - 1);
    }

    /// Also throws away the lines above, but not while a full-screen program covers them.
    pub fn clear(&mut self) {
        self.cells.fill(BLANK);
        (self.at.x, self.at.y) = (0, 0);
        self.wraps_next = false;
        self.forget_kept();
    }

    pub(crate) fn forget_kept(&mut self) {
        (self.kept_count, self.lines_back) = (0, 0);
        if self.covered.is_none() {
            self.kept.clear();
        }
    }

    fn keep_first_line(&mut self) {
        let mut line = [BLANK; MOST_COLUMNS];
        line[..self.columns].copy_from_slice(self.line(0));
        if self.kept.len() == MOST_KEPT {
            self.kept.pop_front();
        } else if self.lines_back > 0 && self.lines_back <= self.kept.len() {
            self.lines_back += 1;
        }
        if self.kept.try_reserve(1).is_ok() {
            self.kept.push_back(line);
        }
        self.kept_count = self.kept.len();
        self.lines_back = self.lines_back.min(self.kept_count);
    }

    pub(crate) fn scroll_up(&mut self) {
        let (top, bottom) = (self.top(), self.bottom());
        if (top, bottom) == (0, self.lines - 1) && self.covered.is_none() {
            self.keep_first_line();
        }
        (top + 1..=bottom).for_each(|y| self.copy_line(y, y - 1));
        self.line_mut(bottom).fill(BLANK);
    }

    pub(crate) fn scroll_down(&mut self) {
        let (top, bottom) = (self.top(), self.bottom());
        (top + 1..=bottom).rev().for_each(|y| self.copy_line(y - 1, y));
        self.line_mut(top).fill(BLANK);
    }

    pub(crate) fn insert_lines(&mut self, count: usize) {
        let (y, bottom) = (self.at.y, self.bottom());
        if (self.top()..=bottom).contains(&y) {
            for _ in 0..count.min(MOST_LINES) {
                (y + 1..=bottom).rev().for_each(|y| self.copy_line(y - 1, y));
                self.line_mut(y).fill(BLANK);
            }
        }
    }

    pub(crate) fn delete_lines(&mut self, count: usize) {
        let (y, bottom) = (self.at.y, self.bottom());
        if (self.top()..=bottom).contains(&y) {
            for _ in 0..count.min(MOST_LINES) {
                (y..bottom).for_each(|y| self.copy_line(y + 1, y));
                self.line_mut(bottom).fill(BLANK);
            }
        }
    }

    pub(crate) fn go_down(&mut self) {
        if self.at.y == self.bottom() {
            self.scroll_up();
        } else if self.at.y < self.lines - 1 {
            self.at.y += 1;
        }
    }

    pub(crate) fn go_up(&mut self) {
        if self.at.y == self.top() {
            self.scroll_down();
        } else {
            self.at.y = self.at.y.saturating_sub(1);
        }
    }

    pub(crate) fn new_line(&mut self) {
        self.at.x = 0;
        self.wraps_next = false;
        self.go_down();
    }

    fn colors(&self) -> (u8, Option<u8>) {
        let pen = self.at.pen;
        if pen.is_inverted { (pen.background.unwrap_or(1), Some(pen.color)) } else { (pen.color, pen.background) }
    }

    fn go_to_tab_stop(&mut self) {
        let stop = ((self.at.x + 8) & !7).min(self.columns - 1);
        let from = self.at.x.min(stop);
        self.line_mut_at(from..stop).for_each(|cell| cell.glyph = b' ');
        self.at.x = self.at.x.max(stop);
        self.wraps_next = false;
    }

    fn line_mut_at(&mut self, columns: core::ops::Range<usize>) -> impl Iterator<Item = &mut Cell> {
        let y = self.at.y;
        self.line_mut(y)[columns].iter_mut()
    }

    pub(crate) fn put(&mut self, byte: u8) {
        const BACK: u8 = 8;
        match byte {
            b'\n' => return self.new_line(),
            b'\r' => self.at.x = 0,
            b'\t' => return self.go_to_tab_stop(),
            BACK => self.at.x = self.at.x.saturating_sub(1),
            ..b' ' | 0x7F => return,
            _ => return self.put_glyph(byte),
        }
        self.wraps_next = false;
    }

    /// The cursor stays in the last column until the next character, so a line that fits exactly does not scroll.
    fn put_glyph(&mut self, glyph: u8) {
        if self.wraps_next && self.never_wraps {
            self.at.x = self.columns - 1;
        } else if self.wraps_next {
            self.at.x = 0;
            self.go_down();
        }
        self.at.x = self.at.x.min(self.columns - 1);
        let (color, background) = self.colors();
        let Place { x, y, .. } = self.at;
        self.line_mut(y)[x] = Cell { glyph, color, background };
        self.wraps_next = x + 1 >= self.columns;
        self.at.x += usize::from(!self.wraps_next);
    }

    pub(crate) fn erase(&mut self, y: usize, columns: core::ops::Range<usize>) {
        let (_, background) = self.colors();
        let end = columns.end.min(self.columns);
        if columns.start < end {
            self.line_mut(y)[columns.start..end].fill(Cell { background, ..BLANK });
        }
    }

    pub(crate) fn delete_glyphs(&mut self, count: usize) {
        let Place { x, y, .. } = self.at;
        let count = count.min(self.columns - x);
        self.line_mut(y).copy_within(x + count.., x);
        self.erase(y, self.columns - count..self.columns);
    }

    pub(crate) fn insert_glyphs(&mut self, count: usize) {
        let Place { x, y, .. } = self.at;
        let count = count.min(self.columns - x);
        let end = self.columns - count;
        self.line_mut(y).copy_within(x..end, x + count);
        self.erase(y, x..x + count);
    }

    /// Without memory the program writes over what is there, as on a terminal that has no second screen.
    pub(crate) fn cover(&mut self) {
        if self.covered.is_some() {
            return;
        }
        let Some(cells) = new_cells() else { return };
        self.covered = Some(Covered {
            cells: core::mem::replace(&mut self.cells, cells),
            place: self.at,
            region: self.region.take(),
            kept_count: self.kept_count,
            lines_back: core::mem::take(&mut self.lines_back),
        });
        (self.at.x, self.at.y) = (0, 0);
        self.wraps_next = false;
    }

    pub(crate) fn uncover(&mut self) {
        let Some(covered) = self.covered.take() else { return };
        self.cells = covered.cells;
        self.at = covered.place;
        self.region = covered.region;
        (self.kept_count, self.lines_back) = (covered.kept_count, covered.lines_back);
        self.wraps_next = false;
        self.stay_inside();
    }

    pub(crate) fn reset(&mut self) {
        self.at.pen = USUAL_PEN;
        (self.region, self.saved) = (None, None);
        (self.never_wraps, self.marks_pastes, self.hides_caret) = (false, false, false);
        self.mouse = crate::mouse::Wishes::NONE;
        self.uncover();
        self.clear();
    }
}
