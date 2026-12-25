use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use formula::sheet::{Fault, Value, shown};
use ulib::Color::{self, *};
use ulib::console::write;
use ulib::{clear, print, set_color};

use super::{App, Area, COLUMNS, Mode, Place};

const CELL_WIDTH: usize = 8;
const VISIBLE_ROWS: usize = 18;
const VISIBLE_COLUMNS: usize = 8;

fn write_in(color: Color, text: &[u8]) {
    set_color(color);
    write(text);
}

fn write_padded(color: Color, text: &[u8], width: usize) {
    let text = &text[..text.len().min(width)];
    write_in(color, text);
    print!("{:1$}", "", width - text.len());
}

fn fault_name(fault: Fault) -> &'static str {
    match fault {
        Fault::Circular => "#CIRC",
        Fault::Syntax => "#ERR",
    }
}

fn scrolled(corner: usize, chosen: usize, visible: usize) -> usize {
    corner.min(chosen).max((chosen + 1).saturating_sub(visible))
}

fn letter(column: usize) -> char {
    char::from(b'A' + column as u8)
}

impl App {
    pub fn show(&mut self) {
        self.corner = Place {
            row: scrolled(self.corner.row, self.chosen.row, VISIBLE_ROWS),
            column: scrolled(self.corner.column, self.chosen.column, VISIBLE_COLUMNS),
        };
        clear();
        if let Mode::Chart(area) = self.mode {
            return self.show_chart(area);
        }
        self.show_title();
        self.show_cells();
        self.show_last_line();
        set_color(Green);
    }

    fn show_title(&self) {
        print!(in Cyan, " sheet ");
        write_in(White, if self.name.is_empty() { b"(untitled)" } else { &self.name });
        if self.is_changed {
            print!(in Orange, " *");
        }
        print!(in Grey, "   {}: ", self.chosen);
        let text = self.sheet.text(self.chosen);
        let value = self.sheet.value(self.chosen);
        let is_formula = text.first() == Some(&b'=');
        let color = match value {
            _ if is_formula => Teal,
            Value::Text => Blue,
            _ => White,
        };
        if text.is_empty() {
            print!("(empty)");
        } else {
            write_in(color, text);
        }
        match value {
            Value::Number(number) if is_formula => {
                print!(in Grey, "  = ");
                print!(in Yellow, "{}", self.formats[self.chosen.column].shown(number, 20));
            }
            Value::Fault(fault) => print!(in Red, "  {}", fault_name(fault)),
            _ => {}
        }
        print!(in Green, "\n");
    }

    fn visible_columns(&self) -> core::ops::Range<usize> {
        self.corner.column..COLUMNS.min(self.corner.column + VISIBLE_COLUMNS)
    }

    fn show_cells(&self) {
        print!("    ");
        for column in self.visible_columns() {
            set_color(if column == self.chosen.column { Yellow } else { Grey });
            print!("   {}    ", letter(column));
            print!(in Green, " ");
        }
        print!("\n");
        for row in self.corner.row..self.corner.row + VISIBLE_ROWS {
            set_color(if row == self.chosen.row { Yellow } else { Grey });
            print!("{:3} ", row + 1);
            for column in self.visible_columns() {
                self.show_cell(Place { row, column });
                print!(in Green, " ");
            }
            print!("\n");
        }
    }

    fn show_cell(&self, place: Place) {
        let text = self.sheet.text(place);
        let value = self.sheet.value(place);
        set_color(match value {
            _ if place == self.chosen => Cyan,
            Value::Fault(_) => Red,
            Value::Text => Blue,
            Value::Number(_) if text.first() == Some(&b'=') => Teal,
            _ => White,
        });
        let shown = match value {
            Value::Fault(fault) => fault_name(fault).into(),
            Value::Number(number) => self.formats[place.column].shown(number, CELL_WIDTH),
            Value::Empty => String::new(),
            Value::Text => {
                write(&text[..text.len().min(CELL_WIDTH)]);
                return print!("{:1$}", "", CELL_WIDTH.saturating_sub(text.len()));
            }
        };
        print!("{shown:>CELL_WIDTH$}");
    }

    fn show_last_line(&self) {
        match &self.mode {
            Mode::Editing(text) => {
                print!(in Yellow, "{} = ", self.chosen);
                write_in(White, text);
            }
            Mode::Command(command) => {
                print!(in Cyan, ":");
                write_in(White, command);
            }
            _ if self.status.is_empty() => {
                print!(in Grey, " arrows  :y/:p copy  :fd/:fr fill  :sort :fmt :find  :u undo  :w  :q");
            }
            _ => {
                print!(in Grey, " ");
                write(&self.status);
            }
        }
    }

    fn chart_label(&self, area: Area, place: Place) -> Vec<u8> {
        const LONGEST_LABEL: usize = 15;
        let beside = if area.first.column == area.last.column && place.column > 0 {
            Some(place.moved(0, -1))
        } else if area.first.row == area.last.row && place.row > 0 {
            Some(place.moved(-1, 0))
        } else {
            None
        };
        let label = beside.map(|beside| self.sheet.text(beside)).filter(|label| !label.is_empty());
        label.map_or_else(|| format!("{place}").into(), |label| label[..label.len().min(LONGEST_LABEL)].into())
    }

    fn show_chart(&self, area: Area) {
        const MOST_BARS: usize = 16;
        const LABEL_WIDTH: usize = 8;
        const NUMBER_WIDTH: usize = 10;
        const LONGEST_BAR: usize = 76 - LABEL_WIDTH - NUMBER_WIDTH - 1;

        print!(in Cyan, " chart ");
        print!(in White, "{}", area.first);
        if area.first != area.last {
            print!(":{}", area.last);
        }
        print!(in Grey, "    (press any key to return)\n\n");
        let numbers = area.places().filter_map(|place| Some((place, self.sheet.value(place).number()?)));
        let bars: Vec<(Place, f64)> = numbers.take(MOST_BARS).collect();
        if bars.is_empty() {
            print!(in Red, " no numeric values in that range\n");
            return set_color(Green);
        }
        let size = |number: f64| if number < 0.0 { -number } else { number };
        let longest = bars
            .iter()
            .map(|&(_, number)| size(number))
            .fold(0.0, |longest, size| if size > longest { size } else { longest });
        for &(place, number) in &bars {
            write_padded(Blue, &self.chart_label(area, place), LABEL_WIDTH);
            let share = if longest > 0.0 { size(number) / longest } else { 0.0 };
            let len = number::to_int(share * LONGEST_BAR as f64 + 0.5) as usize;
            let len = if len == 0 && size(number) > 0.0 { 1 } else { len };
            print!(" ");
            write_padded(if number < 0.0 { Red } else { Teal }, "#".repeat(len).as_bytes(), LONGEST_BAR);
            print!(in Yellow, " {}", shown(number, NUMBER_WIDTH));
            print!(in Green, "\n");
        }
        print!(in Grey, "\n longest bar = {}", shown(longest, 12));
        if bars.len() == MOST_BARS {
            print!("   (first {MOST_BARS} values)");
        }
        set_color(Green);
    }
}
