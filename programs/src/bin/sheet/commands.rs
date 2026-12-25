use alloc::format;
use alloc::vec::Vec;
use core::ops::ControlFlow;

use super::{App, Area, COLUMNS, Format, LONGEST_NAME, Mode, Place, ROWS, shifted};

fn after_spaces(text: &[u8]) -> &[u8] {
    &text[text.iter().take_while(|&&byte| byte == b' ').count()..]
}

impl App {
    pub fn run_command(&mut self, command: &[u8]) -> ControlFlow<()> {
        let command = after_spaces(command);
        match command {
            b"q" if self.is_changed => self.say("unsaved -- :w to save or :q! to discard"),
            b"q" | b"q!" => return ControlFlow::Break(()),
            b"w" => _ = self.save(),
            b"wq" | b"x" if self.save() => return ControlFlow::Break(()),
            b"wq" | b"x" => {}
            [b'w', b' ', name @ ..] => _ = self.save_as(name),
            [b'w', b'q', b' ', name @ ..] if self.save_as(name) => return ControlFlow::Break(()),
            [b'w', b'q', b' ', ..] => {}
            b"chart" => self.chart(b""),
            [b'c', b'h', b'a', b'r', b't', b' ', range @ ..] => self.chart(after_spaces(range)),
            b"u" | b"undo" => self.undo(),
            b"y" => self.copy(),
            b"p" => self.paste(),
            [b'f', b'd', count @ ..] => self.fill(count, true),
            [b'f', b'r', count @ ..] => self.fill(count, false),
            [b'f', b'i', b'n', b'd', text @ ..] => self.find(after_spaces(text)),
            [b'f', b'm', b't', format @ ..] => self.set_format(after_spaces(format)),
            [b's', b'o', b'r', b't', b'd', range @ ..] => self.sort(range, true),
            [b's', b'o', b'r', b't', range @ ..] => self.sort(range, false),
            _ => match Place::parse(command) {
                Some(place) => self.chosen = place,
                None => self.say("unknown command"),
            },
        }
        ControlFlow::Continue(())
    }

    fn save_as(&mut self, name: &[u8]) -> bool {
        let name = after_spaces(name);
        self.name = name[..name.len().min(LONGEST_NAME)].into();
        self.save()
    }

    fn chart(&mut self, range: &[u8]) {
        let area = if range.is_empty() {
            let column = self.chosen.column;
            let mut filled = (0..ROWS).map(|row| Place { row, column }).filter(|&at| !self.sheet.text(at).is_empty());
            let Some(first) = filled.next() else { return self.say("chart: this column is empty") };
            Area { first, last: filled.next_back().unwrap_or(first) }
        } else if let Some(area) = Area::parse(range) {
            area
        } else {
            return self.say("chart: usage  :chart B2:B5  (or :chart for this column)");
        };
        self.status.clear();
        self.mode = Mode::Chart(area);
    }

    fn copy(&mut self) {
        self.copied = Some((self.chosen, self.sheet.text(self.chosen).into()));
        self.say(format!("yanked {}", self.chosen));
    }

    fn paste(&mut self) {
        let Some((from, text)) = &self.copied else { return self.say("nothing yanked -- :y a cell first") };
        let by = |to: usize, from: usize| to as i32 - from as i32;
        let text = shifted(text, by(self.chosen.row, from.row), by(self.chosen.column, from.column));
        self.put(&text);
        self.say("pasted (refs adjusted)");
    }

    fn fill(&mut self, count: &[u8], goes_down: bool) {
        let count = core::str::from_utf8(count.trim_ascii()).ok().and_then(|count| count.parse().ok());
        let Some(count) = count.filter(|&count: &usize| count > 0) else {
            return self.say(if goes_down {
                "usage: :fd N  (fill cell down N rows)"
            } else {
                "usage: :fr N  (fill cell right N cols)"
            });
        };
        self.remember();
        let Place { row, column } = self.chosen;
        let text: Vec<u8> = self.sheet.text(self.chosen).into();
        let room = if goes_down { ROWS - 1 - row } else { COLUMNS - 1 - column };
        for step in 1..=count.min(room) {
            let (rows, columns) = if goes_down { (step, 0) } else { (0, step) };
            let place = Place { row: row + rows, column: column + columns };
            self.sheet.set_text(place, &shifted(&text, rows as i32, columns as i32));
        }
        self.changed();
        self.say(match (room, goes_down) {
            (0, _) => "nothing to fill",
            (_, true) => "filled down",
            (_, false) => "filled right",
        });
    }

    fn find(&mut self, text: &[u8]) {
        if !text.is_empty() {
            self.searched = text[..text.len().min(super::LONGEST)].into();
        }
        if self.searched.is_empty() {
            return self.say("usage: :find TEXT  (then :find repeats)");
        }
        let answer = if let Some(place) = self.sheet.find(&self.searched, self.chosen) {
            self.chosen = place;
            format!("found {place}: ")
        } else {
            "not found: ".into()
        };
        self.say([answer.as_bytes(), &*self.searched].concat());
    }

    fn set_format(&mut self, letters: &[u8]) {
        let Some(format) = Format::from_letter(letters.first().copied().unwrap_or(b'G')) else {
            return self.say("usage: :fmt $ | % | 0..6 | G   (sets column A..Z display)");
        };
        let column = self.chosen.column;
        if self.formats[column] != format {
            self.remember();
            self.formats[column] = format;
            self.is_changed = true;
        }
        self.say(match format {
            Format::General => "format: general",
            Format::Dollars => "format: currency ($)",
            Format::Percent => "format: percent (%)",
            Format::Places(_) => "format: fixed decimals",
        });
    }

    fn sort(&mut self, range: &[u8], is_descending: bool) {
        let Some(Area { first, last }) = Area::parse(range) else {
            return self.say("usage: :sort D2:D5  (sort rows by column D; :sortd = descending)");
        };
        self.remember();
        let is_sorted = !self.sheet.sort_rows(first.row, last.row, first.column, is_descending);
        if !is_sorted {
            self.changed();
        }
        self.chosen = first;
        self.say(match (is_sorted, is_descending) {
            (true, _) => "already sorted",
            (false, true) => "sorted (descending)",
            (false, false) => "sorted (ascending)",
        });
    }
}
