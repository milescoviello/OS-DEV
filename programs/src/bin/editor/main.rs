#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use documents::document::{Document, LARGEST, Way};
use documents::highlight::Language;
use ulib::console::{read_line, show_caret, write};
use ulib::keys::{BACK, DELETE, DOWN, ENTER, ESCAPE, LEFT, PAGE_DOWN, PAGE_UP, RIGHT, TAB, UP, wait_for_key};
use ulib::{clipboard, files, print, program, sleep_ms};

mod screen;

const LONGEST_NAME: usize = 39;
const LONGEST_PASTE: usize = 2048;

const HOME: u8 = 0x01;
const DELETE_AFTER: u8 = 0x04;
const END: u8 = 0x05;
const SHIFT_TAB: u8 = 0x9B;

const fn control(letter: u8) -> u8 {
    0x81 + letter - b'a'
}

const SELECT_ALL: u8 = control(b'a');
const SET_MARK: u8 = control(b'b');
const COPY: u8 = control(b'c');
const FIND: u8 = control(b'f');
const GO_TO: u8 = control(b'g');
const HELP: u8 = control(b'h');
const OPEN: u8 = control(b'o');
const QUIT: u8 = control(b'q');
const REPLACE: u8 = control(b'r');
const SAVE: u8 = control(b's');
const PASTE: u8 = control(b'v');
const SAVE_AS: u8 = control(b'w');
const CUT: u8 = control(b'x');
const REDO: u8 = control(b'y');
const UNDO: u8 = control(b'z');

enum Question {
    Find,
    GoTo,
    Replace,
    ReplaceBy(Vec<u8>),
    SaveAs,
    Open,
}

impl Question {
    fn text(&self) -> &'static str {
        match self {
            Self::Find => "find: ",
            Self::GoTo => "goto line: ",
            Self::Replace => "replace: ",
            Self::ReplaceBy(_) => "with: ",
            Self::SaveAs => "save as: ",
            Self::Open => "open: ",
        }
    }

    fn accepts(&self, key: u8, len: usize) -> bool {
        const LONGEST_NUMBER: usize = 8;
        const LONGEST_ANSWER: usize = 39;
        match self {
            Self::GoTo => key.is_ascii_digit() && len < LONGEST_NUMBER,
            _ => matches!(key, b' '..DELETE) && len < LONGEST_ANSWER,
        }
    }
}

enum Mode {
    Typing,
    Help,
    Asking(Question, Vec<u8>),
}

struct Editor {
    document: Document,
    name: Vec<u8>,
    language: Option<Language>,
    searched: Vec<u8>,
}

fn load(name: &[u8]) -> Document {
    Document::new(files::read_start(name, LARGEST).unwrap_or_default())
}

impl Editor {
    fn new(name: &[u8]) -> Self {
        let name = &name[..name.len().min(LONGEST_NAME)];
        Self { document: load(name), name: name.into(), language: Language::of_file(name), searched: Vec::new() }
    }

    fn write_file(&self) -> bool {
        files::write(&self.name, &self.document.text)
    }

    fn show_for(&self, message: &str, ms: u32) {
        self.show(message.as_bytes());
        sleep_ms(ms);
    }

    fn save(&mut self) {
        let message = if self.document.is_read_only {
            "\n[not saved: file too large]"
        } else if self.write_file() {
            "\n[saved]"
        } else {
            "\n[save failed]"
        };
        self.show_for(message, 300);
        self.document.is_changed &= message != "\n[saved]";
    }

    fn save_and_leave(&self) {
        let message = if self.document.is_read_only {
            "\n[not saved: file too large to edit]"
        } else if self.write_file() {
            "\n[saved - bye]"
        } else {
            "\n[save failed]"
        };
        self.show_for(message, 400);
    }

    fn save_as(&mut self, name: &[u8]) {
        self.name = name.into();
        self.language = Language::of_file(name);
        let is_saved = self.write_file();
        self.show_for(if is_saved { "\n[saved]" } else { "\n[save failed]" }, 400);
        self.document.is_changed &= !is_saved;
    }

    fn open(&mut self, name: &[u8]) {
        if self.document.is_read_only || self.write_file() {
            *self = Self { searched: core::mem::take(&mut self.searched), ..Self::new(name) };
        } else {
            self.show_for("\n[save failed - open cancelled]", 400);
        }
    }

    fn find(&mut self, wanted: Vec<u8>) -> bool {
        self.searched = wanted;
        let after = self.document.find(&self.searched, self.document.cursor + 1);
        let found = after.or_else(|| self.document.find(&self.searched, 0));
        self.document.cursor = found.unwrap_or(self.document.cursor);
        found.is_some()
    }

    fn answer(&mut self, question: Question, answer: Vec<u8>) -> Mode {
        match question {
            Question::Find => {
                if !self.find(answer) {
                    self.show(b"\n[not found]");
                    return Mode::Typing;
                }
            }
            Question::GoTo => {
                let number = answer.iter().fold(0, |number, digit| number * 10 + usize::from(digit - b'0'));
                self.document.move_to_line(number);
            }
            Question::Replace => {
                let next = Mode::Asking(Question::ReplaceBy(answer), Vec::new());
                self.show_mode(&next);
                return next;
            }
            Question::ReplaceBy(wanted) => {
                let count = self.document.replace_all(&wanted, &answer);
                self.show(format!("\n[{count} replaced]").as_bytes());
                return Mode::Typing;
            }
            Question::SaveAs if !answer.is_empty() => self.save_as(&answer),
            Question::Open if !answer.is_empty() => self.open(&answer),
            Question::SaveAs | Question::Open => {}
        }
        self.show(b"");
        Mode::Typing
    }

    fn press_in_answer(&mut self, question: Question, mut answer: Vec<u8>, key: u8) -> Mode {
        match key {
            ENTER | b'\r' => return self.answer(question, answer),
            ESCAPE => {
                self.show(b"");
                return Mode::Typing;
            }
            BACK | DELETE => _ = answer.pop(),
            key if question.accepts(key, answer.len()) => answer.push(key),
            _ => return Mode::Asking(question, answer),
        }
        let mode = Mode::Asking(question, answer);
        self.show_mode(&mode);
        mode
    }

    fn edit(&mut self, key: u8) {
        let document = &mut self.document;
        match key {
            UNDO => document.undo(),
            REDO => document.redo(),
            SET_MARK => document.mark = if document.mark.is_some() { None } else { Some(document.cursor) },
            SELECT_ALL => (document.mark, document.cursor) = (Some(0), document.text.len()),
            COPY => _ = clipboard::copy(document.copy()),
            CUT if !document.is_read_only => _ = clipboard::copy(&document.cut()),
            PASTE => document.paste(clipboard::paste(&mut [0; LONGEST_PASTE])),
            ENTER | b'\r' => document.break_line(),
            BACK | DELETE => document.delete_before(),
            DELETE_AFTER => document.delete_after(),
            LEFT => document.cursor = document.cursor.saturating_sub(1),
            RIGHT => document.cursor = (document.cursor + 1).min(document.text.len()),
            UP => document.move_line(Way::Up),
            DOWN => document.move_line(Way::Down),
            PAGE_UP => (1..screen::ROWS).for_each(|_| document.move_line(Way::Up)),
            PAGE_DOWN => (1..screen::ROWS).for_each(|_| document.move_line(Way::Down)),
            HOME => document.cursor = document.line_start(document.cursor),
            END => document.cursor = document.line_end(document.cursor),
            TAB => document.tab(),
            SHIFT_TAB => document.dedent(),
            b'}' => document.close_brace(),
            b' '..DELETE => document.insert(key),
            _ => {}
        }
    }

    fn press(&mut self, key: u8) -> Option<Mode> {
        let ask = |question, answer| Some(Mode::Asking(question, answer));
        match key {
            ESCAPE => {
                self.save_and_leave();
                return None;
            }
            QUIT => {
                self.show_for("\n[quit - changes not saved]", 350);
                return None;
            }
            HELP => return Some(Mode::Help),
            FIND => return ask(Question::Find, self.searched.clone()),
            GO_TO => return ask(Question::GoTo, Vec::new()),
            REPLACE => return ask(Question::Replace, Vec::new()),
            SAVE_AS if !self.document.is_read_only => return ask(Question::SaveAs, Vec::new()),
            OPEN => return ask(Question::Open, Vec::new()),
            SAVE => self.save(),
            _ => self.edit(key),
        }
        Some(Mode::Typing)
    }
}

fn ask_for_name(room: &mut [u8; LONGEST_NAME]) -> &[u8] {
    let len = program::argument(room).len();
    if len > 0 {
        print!("\n  editing ");
        write(&room[..len]);
        print!("\n");
        return &room[..len];
    }
    print!("\n  file to edit: ");
    match read_line(room) {
        [] => b"NOTE.TXT",
        name => name,
    }
}

fn run() {
    let mut editor = Editor::new(ask_for_name(&mut [0; LONGEST_NAME]));
    show_caret(false);
    let mut mode = Mode::Typing;
    editor.show(b"");
    loop {
        let key = wait_for_key();
        if !matches!(key, UP | DOWN | PAGE_UP | PAGE_DOWN) {
            editor.document.forget_column();
        }
        mode = match mode {
            Mode::Asking(question, answer) => editor.press_in_answer(question, answer, key),
            Mode::Help => {
                editor.show(b"");
                Mode::Typing
            }
            Mode::Typing => {
                let Some(mode) = editor.press(key) else { return };
                editor.show_mode(&mode);
                mode
            }
        };
    }
}

ulib::main!(run);
