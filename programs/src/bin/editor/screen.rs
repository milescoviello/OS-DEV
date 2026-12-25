use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use documents::highlight::{Highlighter, Part};
use ulib::Color::{self, *};
use ulib::console::{print_cells, write};
use ulib::{clear, print, set_color};

use super::{Editor, Mode};

pub const ROWS: usize = 16;
const COLUMNS: usize = 39;
const MOST_SHOWN: usize = 2046;

fn color(part: Part) -> Color {
    match part {
        Part::Plain => Green,
        Part::Comment => Grey,
        Part::Text => Orange,
        Part::Keyword => Blue,
        Part::Number => Violet,
        Part::Directive => Teal,
    }
}

fn row_starts(text: &[u8]) -> impl Iterator<Item = usize> {
    let mut column = 0;
    let after = text.iter().enumerate().filter_map(move |(at, &byte)| {
        column = if byte == b'\n' || column + 1 == COLUMNS { 0 } else { column + 1 };
        (column == 0).then_some(at + 1)
    });
    core::iter::once(0).chain(after)
}

fn line_number(number: Option<usize>) -> impl Iterator<Item = (u8, Color)> {
    const WIDTH: usize = 4;
    let text = number.map_or_else(String::new, |number| format!("{number}"));
    let text = format!("{:>WIDTH$} ", &text[text.len().saturating_sub(WIDTH)..]);
    text.into_bytes().into_iter().map(|byte| (byte, Grey))
}

fn count_lines(text: &[u8]) -> usize {
    text.iter().filter(|&&byte| byte == b'\n').count() + 1
}

impl Editor {
    fn status(&self) -> Vec<u8> {
        const LONGEST_START: usize = 31;
        let document = &self.document;
        let mut status: Vec<u8> = if document.is_changed { "EDIT *" } else { "EDIT " }.into();
        status.extend_from_slice(&self.name);
        status.truncate(LONGEST_START);
        let help =
            if document.is_read_only { "  ESC=quit [RO: file too big]  " } else { "  ESC/^S=save ^Q=quit ^H=help  " };
        let line = count_lines(&document.text[..document.cursor]);
        let column = document.cursor - document.line_start(document.cursor) + 1;
        let lines = count_lines(&document.text);
        let place = format!("{help}{}b  L{line}/{lines} C{column}", document.text.len());
        status.extend_from_slice(place.as_bytes());
        status
    }

    fn colors(&self, start: usize, end: usize) -> Vec<Color> {
        let text = &self.document.text;
        let mut colors = if let Some(language) = self.language {
            let mut highlighter = Highlighter::new(language);
            highlighter.parts(text, 0..start);
            highlighter.parts(text, start..end).into_iter().map(color).collect()
        } else {
            [Green].repeat(end - start)
        };
        let cursor = self.document.cursor;
        let is_bracket = |at: &usize| text.get(*at).is_some_and(|byte| b"()[]{}".contains(byte));
        let bracket = Some(cursor).filter(is_bracket).or_else(|| cursor.checked_sub(1).filter(is_bracket));
        let other = bracket.and_then(|bracket| self.document.matching_bracket(bracket));
        for place in [bracket, other].into_iter().flatten().filter_map(|at| at.checked_sub(start)) {
            if let Some(color) = colors.get_mut(place) {
                *color = Pink;
            }
        }
        colors
    }

    fn cells(&self) -> Vec<(u8, Color)> {
        let document = &self.document;
        let text = &document.text;
        let row = row_starts(&text[..document.cursor]).count() - 1;
        let start = row_starts(text).nth(row.saturating_sub(ROWS / 2)).unwrap_or(text.len());
        let end = text.len().min(start + MOST_SHOWN);
        let colors = self.colors(start, end);
        let selection = document.selection().unwrap_or(0..0);
        let begins_line = |at: usize| at == 0 || text[at - 1] == b'\n';

        let mut line = count_lines(&text[..start]);
        let mut cells: Vec<(u8, Color)> = line_number(begins_line(start).then_some(line)).collect();
        let (mut row, mut column) = (0, 0);
        for at in start..=end {
            let shown_color = |color| if selection.contains(&at) { Yellow } else { color };
            if at == document.cursor {
                cells.push((b'|', shown_color(Green)));
            }
            let Some(&byte) = text.get(at) else { break };
            cells.push((byte, shown_color(colors.get(at - start).copied().unwrap_or(Green))));
            column += 1;
            if byte != b'\n' && column < COLUMNS {
                continue;
            }
            (row, column) = (row + 1, 0);
            if row == ROWS {
                break;
            }
            line += usize::from(byte == b'\n');
            cells.extend(line_number(begins_line(at + 1).then_some(line)));
        }
        cells
    }

    pub fn show(&self, message: &[u8]) {
        clear();
        set_color(Cyan);
        write(&self.status());
        print!("\n");
        print_cells(self.cells());
        set_color(Green);
        write(message);
    }

    pub fn show_mode(&self, mode: &Mode) {
        match mode {
            Mode::Typing => self.show(b""),
            Mode::Help => show_help(),
            Mode::Asking(question, answer) => {
                self.show(&[b"\n", question.text().as_bytes(), answer, b"_"].concat());
            }
        }
    }
}

fn show_help() {
    clear();
    print!(in Cyan, "EDITOR KEYS  (any key returns)\n");
    print!(in Green, "arrows Home End PgUp PgDn   move\n");
    print!("^S save  ^W save as  ^O open  ^Q quit  ESC save+quit\n");
    print!("^Z undo    ^Y redo\n");
    print!("^F find    ^R replace  ^G go to line\n");
    print!("^B set mark, then move to select   ^A select all\n");
    print!("^C copy    ^X cut      ^V paste\n");
    print!("Tab indent (selection)  Shift-Tab dedent   Del fwd-delete\n");
}
