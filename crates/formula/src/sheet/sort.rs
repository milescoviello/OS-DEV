use core::cmp::Ordering;

use alloc::vec::Vec;

use super::{COLUMNS, Place, ROWS, Sheet, shifted};
use crate::functions::sort_by;

impl Sheet {
    fn order(&self, a: Place, b: Place) -> Ordering {
        match (self.value(a).number(), self.value(b).number()) {
            (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => self.text(a).cmp(self.text(b)),
        }
    }

    pub fn sort_rows(&mut self, first: usize, last: usize, column: usize, is_descending: bool) -> bool {
        let last = last.min(ROWS - 1);
        let mut rows: Vec<usize> = (first..=last).collect();
        sort_by(&mut rows, |&a, &b| {
            let [a, b] = [a, b].map(|row| Place { row, column });
            let is_empty = |place| self.text(place).is_empty();
            let order = self.order(a, b);
            let order = if is_descending { order.reverse() } else { order };
            is_empty(a).cmp(&is_empty(b)).then(if is_empty(a) { Ordering::Equal } else { order }).is_gt()
        });
        if rows.is_sorted() {
            return false;
        }
        let before = self.texts.clone();
        for (to, from) in (first..).zip(rows) {
            let moved_by = to as i32 - from as i32;
            for column in 0..COLUMNS {
                let text = &before[Place { row: from, column }.index()];
                let text = if moved_by == 0 { text.clone() } else { shifted(text, moved_by, 0) };
                self.texts[Place { row: to, column }.index()] = text;
            }
        }
        true
    }
}
