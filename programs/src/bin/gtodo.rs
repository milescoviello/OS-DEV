#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, GREEN, LABEL};
use ulib::keys::{BACK, DELETE, DOWN, ENTER, ESCAPE, UP};
use ulib::{Canvas, canvas, clipboard, files, poll_key, sleep_ms};

const SIZE: [i32; 2] = [460, 320];
const SCREEN_Y: i32 = 34;
const SCREEN_HEIGHT: i32 = SIZE[1] - SCREEN_Y - 22;
const LINE: i32 = 22;
const MOST_ITEMS: usize = 24;
const LONGEST: usize = 51;
const FILE: &str = "TODO.TXT";

struct Item {
    text: Vec<u8>,
    is_done: bool,
}

struct Edit {
    text: Vec<u8>,
    is_new: bool,
}

struct List {
    items: Vec<Item>,
    chosen: usize,
    edit: Option<Edit>,
}

fn load() -> Vec<Item> {
    let mut room = [0; 4095];
    let text = files::read(FILE, &mut room).unwrap_or_default();
    let text = text.split(|&byte| byte == 0).next().unwrap_or_default();
    let items = text.split(|&byte| byte == b'\n').filter_map(|line| {
        let ([state, _], text) = line.split_first_chunk()?;
        Some(Item { text: text[..text.len().min(LONGEST)].into(), is_done: *state == b'1' })
    });
    items.take(MOST_ITEMS).collect()
}

impl List {
    fn save(&self) {
        let mut text = Vec::new();
        for item in &self.items {
            text.extend_from_slice(if item.is_done { b"1 " } else { b"0 " });
            text.extend_from_slice(&item.text);
            text.push(b'\n');
        }
        files::write(FILE, &text);
    }

    fn add(&mut self, text: Vec<u8>) {
        if !text.is_empty() && self.items.len() < MOST_ITEMS {
            self.chosen = self.items.len();
            self.items.push(Item { text, is_done: false });
            self.save();
        }
    }

    fn paste(&mut self) {
        let mut room = [0; LONGEST];
        let line = clipboard::paste(&mut room).split(|&byte| byte == 0 || byte == b'\n').next();
        self.add(line.unwrap_or_default().into());
    }

    fn after_removal(&mut self) {
        self.chosen = self.chosen.min(self.items.len().saturating_sub(1));
        self.save();
    }

    fn press(&mut self, key: u8) {
        let has_items = !self.items.is_empty();
        match key {
            b'a' | b'A' => self.edit = Some(Edit { text: Vec::new(), is_new: true }),
            b'v' | b'V' => self.paste(),
            b'e' | b'E' if has_items => {
                self.edit = Some(Edit { text: self.items[self.chosen].text.clone(), is_new: false });
            }
            UP | b'w' => self.chosen = self.chosen.saturating_sub(1),
            DOWN | b's' if self.chosen + 1 < self.items.len() => self.chosen += 1,
            b' ' if has_items => {
                self.items[self.chosen].is_done ^= true;
                self.save();
            }
            b'd' | b'D' if has_items => {
                self.items.remove(self.chosen);
                self.after_removal();
            }
            b'c' | b'C' if has_items => {
                self.items.retain(|item| !item.is_done);
                self.after_removal();
            }
            _ => {}
        }
    }

    fn type_key(&mut self, mut edit: Edit, key: u8) {
        match key {
            ESCAPE => return,
            ENTER | b'\r' => {
                if edit.is_new {
                    self.add(edit.text);
                } else if !edit.text.is_empty() {
                    self.items[self.chosen].text = edit.text;
                    self.save();
                }
                return;
            }
            BACK | DELETE => _ = edit.text.pop(),
            b' '..DELETE if edit.text.len() < LONGEST => edit.text.push(key),
            _ => {}
        }
        self.edit = Some(edit);
    }

    fn draw(&self, surface: &mut Surface) {
        surface.faceplate(SIZE);
        surface.heading(14, "TO-DO LIST", SIZE[0]);
        let done = self.items.iter().filter(|item| item.is_done).count();
        let count = format!("{done}/{}", self.items.len());
        surface.write([SIZE[0] - 40 - count.len() as i32 * 8, 10], &count, DIM);
        surface.screen([8, SCREEN_Y, SIZE[0] - 16, SCREEN_HEIGHT]);
        let first_line = SCREEN_Y + 10;
        if self.items.is_empty() && self.edit.is_none() {
            surface.write([20, first_line + 2], "(empty - press a to add an item)", DIM);
        }
        let lines = (first_line..=SCREEN_Y + SCREEN_HEIGHT - 18).step_by(LINE as usize);
        for ((index, item), y) in self.items.iter().enumerate().zip(lines) {
            if index == self.chosen && self.edit.is_none() {
                surface.fill(Rect::new(10, y - 2, SIZE[0] - 20, 20), 0x16_221C);
                surface.fill(Rect::new(10, y - 2, 2, 20), AMBER);
            }
            let (mark, mark_color, color) = if item.is_done { ("[x]", GREEN, DIM) } else { ("[ ]", DARK_AMBER, LABEL) };
            surface.write([18, y], mark, mark_color);
            surface.write([54, y], &item.text, color);
        }
        if let Some(edit) = &self.edit {
            let y = (first_line + self.items.len() as i32 * LINE + 4).min(SCREEN_Y + SCREEN_HEIGHT - LINE);
            surface.write([18, y], if edit.is_new { "New:" } else { "Edit:" }, GREEN);
            surface.write([58, y], &edit.text, AMBER);
            surface.fill(Rect::new(58 + edit.text.len() as i32 * 8, y, 8, 16), DARK_AMBER);
        }
        let help = match self.edit {
            Some(_) => "Enter save    Esc cancel",
            None => "a add  e edit  v paste  space done  d del  c clear  q quit",
        };
        surface.write([14, SIZE[1] - 14], help, DIM);
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut list = List { items: load(), chosen: 0, edit: None };
    let mut is_changed = true;
    loop {
        if is_changed {
            list.draw(&mut canvas.surface());
            canvas.show();
        }
        let key = poll_key();
        is_changed = key.is_some();
        match (key, list.edit.take()) {
            (None, edit) => list.edit = edit,
            (Some(key), Some(edit)) => list.type_key(edit, key),
            (Some(b'q' | ESCAPE), None) => return Ok(()),
            (Some(key), None) => list.press(key),
        }
        sleep_ms(40);
    }
}

ulib::main!(run);
