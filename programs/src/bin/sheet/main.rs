#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;
use core::ops::ControlFlow;

use formula::sheet::{Area, COLUMNS, Format, LONGEST, Place, ROWS, Sheet, shifted};
use ulib::keys::{BACK, DELETE, DOWN, ENTER, ESCAPE, LEFT, RIGHT, UP};
use ulib::{clear, files, poll_key, program, sleep_ms};

mod commands;
mod screen;

const LONGEST_NAME: usize = 63;
const LONGEST_COMMAND: usize = 71;
const FORMAT_LINE: &[u8] = b"%fmt ";

enum Mode {
    Moving,
    Editing(Vec<u8>),
    Command(Vec<u8>),
    Chart(Area),
}

struct Undo {
    texts: Vec<Vec<u8>>,
    formats: [Format; COLUMNS],
    is_undone: bool,
}

struct App {
    sheet: Sheet,
    formats: [Format; COLUMNS],
    chosen: Place,
    corner: Place,
    mode: Mode,
    is_changed: bool,
    name: Vec<u8>,
    status: Vec<u8>,
    copied: Option<(Place, Vec<u8>)>,
    searched: Vec<u8>,
    undo: Option<Undo>,
}

const DEMO: &[(&str, &str)] = &[
    ("A1", "Region"),
    ("B1", "Q1"),
    ("C1", "Q2"),
    ("D1", "Total"),
    ("E1", "Pass?"),
    ("A2", "North"),
    ("B2", "120"),
    ("C2", "150"),
    ("D2", "=B2+C2"),
    ("E2", "=IF(D2>=250,1,0)"),
    ("A3", "South"),
    ("B3", "90"),
    ("C3", "110"),
    ("D3", "=B3+C3"),
    ("E3", "=IF(D3>=250,1,0)"),
    ("A4", "East"),
    ("B4", "60"),
    ("C4", "95"),
    ("D4", "=B4+C4"),
    ("E4", "=IF(D4>=250,1,0)"),
    ("A5", "West"),
    ("B5", "200"),
    ("C5", "180"),
    ("D5", "=B5+C5"),
    ("E5", "=IF(D5>=250,1,0)"),
    ("A6", "Total"),
    ("B6", "=SUM(B2:B5)"),
    ("C6", "=SUM(C2:C5)"),
    ("D6", "=SUM(D2:D5)"),
    ("E6", "=SUM(E2:E5)"),
    ("A8", "Avg/qtr"),
    ("B8", "=AVERAGE(B2:B5)"),
    ("C8", "=AVERAGE(C2:C5)"),
    ("D8", "=AVERAGE(D2:D5)"),
    ("A10", "Best"),
    ("B10", "=MAX(D2:D5)"),
    ("A11", "StdDev"),
    ("B11", "=STDEV(B2:B5)"),
];

fn demo() -> Sheet {
    let mut sheet = Sheet::default();
    for (name, text) in DEMO {
        if let Some(place) = Place::parse(name.as_bytes()) {
            sheet.set_text(place, text.as_bytes());
        }
    }
    sheet
}

fn is_csv(name: &[u8]) -> bool {
    name.last_chunk::<4>().is_some_and(|end| end.eq_ignore_ascii_case(b".csv"))
}

fn parse_file(text: &[u8]) -> (Sheet, [Format; COLUMNS]) {
    let mut sheet = Sheet::default();
    let mut formats = [Format::General; COLUMNS];
    for line in text.split(|&byte| byte == b'\n') {
        let line = &line[line.iter().take_while(|&&byte| byte == b' ').count()..];
        if let Some(letters) = line.strip_prefix(FORMAT_LINE) {
            let shown = letters.iter().map(|&letter| Format::from_letter(letter).unwrap_or_default());
            formats.iter_mut().zip(shown).for_each(|(format, shown)| *format = shown);
        } else if !matches!(line.first(), None | Some(b'#' | b'%')) {
            let (name, text) = line.split_at(line.iter().take_while(|byte| byte.is_ascii_alphanumeric()).count());
            if let Some(place) = Place::parse(name) {
                sheet.set_text(place, text.strip_prefix(b" ").unwrap_or(text));
            }
        }
    }
    (sheet, formats)
}

fn write_file(sheet: &Sheet, formats: [Format; COLUMNS]) -> Vec<u8> {
    let mut text = Vec::new();
    if formats != [Format::General; COLUMNS] {
        text.extend_from_slice(FORMAT_LINE);
        text.extend(formats.map(Format::letter));
        text.push(b'\n');
    }
    for (place, cell) in Place::all().zip(&sheet.texts).filter(|(_, cell)| !cell.is_empty()) {
        text.extend_from_slice(format!("{place} ").as_bytes());
        text.extend_from_slice(cell);
        text.push(b'\n');
    }
    text
}

impl App {
    fn new(sheet: Sheet, status: &str) -> Self {
        Self {
            sheet,
            formats: [Format::General; COLUMNS],
            chosen: Place::default(),
            corner: Place::default(),
            mode: Mode::Moving,
            is_changed: false,
            name: Vec::new(),
            status: status.into(),
            copied: None,
            searched: Vec::new(),
            undo: None,
        }
    }

    fn open(name: &[u8]) -> Self {
        const MOST_BYTES: usize = 256 << 10;
        let mut app = match files::read_start(name, MOST_BYTES) {
            None => Self::new(Sheet::default(), "new file"),
            Some(text) if is_csv(name) => Self::new(Sheet::from_csv(&text), "loaded CSV"),
            Some(text) => {
                let (sheet, formats) = parse_file(&text);
                Self { formats, ..Self::new(sheet, "loaded") }
            }
        };
        app.name = name.into();
        app
    }

    fn say(&mut self, text: impl Into<Vec<u8>>) {
        self.status = text.into();
    }

    fn save(&mut self) -> bool {
        if self.name.is_empty() {
            self.say("no filename: use :w NAME");
            return false;
        }
        let text = if is_csv(&self.name) { self.sheet.to_csv() } else { write_file(&self.sheet, self.formats) };
        let is_saved = files::write(&self.name, &text);
        if is_saved {
            self.is_changed = false;
            self.say([b"saved ", &*self.name].concat());
        } else {
            self.say("save FAILED");
        }
        is_saved
    }

    fn remember(&mut self) {
        self.undo = Some(Undo { texts: self.sheet.texts.clone(), formats: self.formats, is_undone: false });
    }

    fn undo(&mut self) {
        let Some(undo) = &mut self.undo else { return self.say("nothing to undo") };
        core::mem::swap(&mut self.sheet.texts, &mut undo.texts);
        core::mem::swap(&mut self.formats, &mut undo.formats);
        undo.is_undone ^= true;
        let message = if undo.is_undone { "undone -- :u again to redo" } else { "redone -- :u again to undo" };
        self.changed();
        self.say(message);
    }

    fn changed(&mut self) {
        self.is_changed = true;
        self.sheet.update();
    }

    fn put(&mut self, text: &[u8]) {
        self.remember();
        self.sheet.set_text(self.chosen, text);
        self.changed();
    }

    fn step(&mut self, key: u8) -> bool {
        let (rows, columns) = match key {
            UP => (-1, 0),
            DOWN => (1, 0),
            LEFT => (0, -1),
            RIGHT => (0, 1),
            _ => return false,
        };
        self.chosen = self.chosen.moved(rows, columns);
        true
    }

    fn press(&mut self, key: u8) {
        self.status.clear();
        match key {
            _ if self.step(key) => {}
            BACK | DELETE => {
                if !self.sheet.text(self.chosen).is_empty() {
                    self.put(b"");
                }
            }
            ENTER | b'\r' => self.mode = Mode::Editing(self.sheet.text(self.chosen).into()),
            b':' => self.mode = Mode::Command(Vec::new()),
            b' '..DELETE => self.mode = Mode::Editing([key].into()),
            _ => {}
        }
    }

    fn press_in_edit(&mut self, mut text: Vec<u8>, key: u8) {
        match key {
            ESCAPE => return self.status.clear(),
            ENTER | b'\r' | UP | DOWN | LEFT | RIGHT => {
                self.put(&text);
                self.status.clear();
                self.step(if matches!(key, ENTER | b'\r') { DOWN } else { key });
                return;
            }
            BACK | DELETE => _ = text.pop(),
            b' '..DELETE if text.len() < LONGEST => text.push(key),
            _ => {}
        }
        self.mode = Mode::Editing(text);
    }

    fn press_in_command(&mut self, mut command: Vec<u8>, key: u8) -> ControlFlow<()> {
        match key {
            ESCAPE => {
                self.status.clear();
                return ControlFlow::Continue(());
            }
            ENTER | b'\r' => return self.run_command(&command),
            BACK | DELETE => _ = command.pop(),
            b' '..DELETE if command.len() < LONGEST_COMMAND => command.push(key),
            _ => {}
        }
        self.mode = Mode::Command(command);
        ControlFlow::Continue(())
    }
}

fn run() {
    let mut room = [0; LONGEST_NAME];
    let mut app = match &*program::argument(&mut room) {
        [] | b"demo" => App::new(demo(), "demo sheet -- edit freely, :w NAME to save"),
        name => App::open(name),
    };
    app.sheet.update();
    loop {
        app.show();
        let key = loop {
            match poll_key() {
                Some(key) => break key,
                None => sleep_ms(15),
            }
        };
        match core::mem::replace(&mut app.mode, Mode::Moving) {
            Mode::Moving => app.press(key),
            Mode::Editing(text) => app.press_in_edit(text, key),
            Mode::Chart(_) => app.status.clear(),
            Mode::Command(command) => {
                if app.press_in_command(command, key).is_break() {
                    return clear();
                }
            }
        }
    }
}

ulib::main!(run);
