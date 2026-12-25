use crate::{BLANK, Cell, Terminal};

#[derive(Clone, Copy)]
pub(crate) struct Selection {
    first: (usize, usize),
    last: (usize, usize),
}

impl Selection {
    fn ends(&self) -> ((usize, usize), (usize, usize)) {
        (self.first.min(self.last), self.first.max(self.last))
    }
}

pub struct ScrollBar {
    pub lines_above: usize,
    pub all_lines: usize,
}

impl Terminal {
    pub fn cell(&self, row: usize, column: usize) -> Cell {
        let line = self.kept_count - self.lines_back + row;
        let line = match line.checked_sub(self.kept_count) {
            None => self.kept.get(line).map_or(&[][..], |kept| &kept[..self.columns]),
            Some(line) if line < self.lines => self.line(line),
            Some(_) => &[],
        };
        let is_kept = self.lines_back > row;
        let cell = line.get(column).copied().unwrap_or(BLANK);
        if is_kept { Cell { background: None, ..cell } } else { cell }
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.at.x, self.at.y)
    }

    pub fn kept(&self) -> (usize, usize) {
        (self.kept_count, self.lines_back)
    }

    pub fn scroll_bar(&self) -> Option<ScrollBar> {
        let lines_above = self.kept_count - self.lines_back;
        (self.kept_count > 0).then_some(ScrollBar { lines_above, all_lines: self.kept_count + self.lines })
    }

    pub fn caret(&self) -> Option<(usize, usize, u8)> {
        let row = self.at.y + self.lines_back;
        let glyph = self.line(self.at.y).get(self.at.x).map_or(b' ', |cell| cell.glyph);
        (row < self.lines && !self.hides_caret).then_some((row, self.at.x, glyph))
    }

    fn look_at(&mut self, lines_back: usize) -> bool {
        let lines_back = lines_back.min(self.kept_count);
        core::mem::replace(&mut self.lines_back, lines_back) != lines_back
    }

    pub fn look_further_back(&mut self, lines: usize) -> bool {
        self.look_at(self.lines_back + lines)
    }

    pub fn look_less_back(&mut self, lines: usize) -> bool {
        self.look_at(self.lines_back.saturating_sub(lines))
    }

    pub fn look_at_newest(&mut self) -> bool {
        self.look_at(0)
    }

    pub fn look_at_part(&mut self, part: i32, of: i32) -> bool {
        if of <= 0 {
            return false;
        }
        let rest = (of - part.clamp(0, of)) as usize;
        self.look_at(self.kept_count * rest / of as usize)
    }

    fn place(&self, row: i32, column: i32) -> (usize, usize) {
        (row.clamp(0, self.lines as i32 - 1) as usize, column.clamp(0, self.columns as i32) as usize)
    }

    pub fn start_selection(&mut self, row: i32, column: i32) {
        let place = self.place(row, column);
        self.selection = Some(Selection { first: place, last: place });
    }

    pub fn extend_selection(&mut self, row: i32, column: i32) -> bool {
        let last = self.place(row, column);
        self.selection.as_mut().map(|selection| selection.last = last).is_some()
    }

    pub fn end_selection(&mut self) -> bool {
        self.selection.take().is_some()
    }

    pub fn select_word(&mut self, row: i32, column: i32) -> bool {
        let Some(row) = usize::try_from(row).ok().filter(|&row| row < self.lines) else { return false };
        let column = column.clamp(0, self.columns as i32 - 1) as usize;
        let is_word = |column: &usize| self.cell(row, *column).glyph != b' ';
        if !is_word(&column) {
            self.selection = None;
            return false;
        }
        let start = (0..=column).rev().take_while(is_word).last().unwrap_or(column);
        let end = (column..self.columns).take_while(is_word).last().unwrap_or(column);
        self.selection = Some(Selection { first: (row, start), last: (row, end + 1) });
        true
    }

    pub fn selected(&self, row: usize) -> core::ops::Range<usize> {
        let Some(((first, start), (last, end))) = self.selection.map(|selection| selection.ends()) else { return 0..0 };
        if !(first..=last).contains(&row) {
            return 0..0;
        }
        let start = if row == first { start } else { 0 };
        let end = if row == last { end } else { self.columns };
        start..end.min(self.columns)
    }

    /// The blanks at the end of a line are left out, because nobody typed them.
    pub fn selected_text(&self, out: &mut [u8]) -> Option<usize> {
        let ((first, start), (last, end)) = self.selection?.ends();
        if (first, start) == (last, end) {
            return None;
        }
        let mut len = 0;
        for row in first..=last.min(self.lines - 1) {
            let mut end = len;
            for column in self.selected(row) {
                let Some(place) = out.get_mut(len) else { break };
                *place = self.cell(row, column).glyph;
                len += 1;
                if *place != b' ' {
                    end = len;
                }
            }
            len = end;
            if row < last
                && let Some(place) = out.get_mut(len)
            {
                *place = b'\n';
                len += 1;
            }
        }
        Some(len)
    }
}
