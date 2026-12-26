use alloc::vec::Vec;

use crate::address;
use crate::browser::{BAR, Browser, Mode};
use crate::form::MAX_VALUE;
use crate::input::LINE;
use crate::platform::Platform;
use crate::token::{Target, Token};

pub type ToCopy = Vec<u8>;

#[derive(Clone, Copy)]
pub enum Held {
    Nothing,
    ScrollBar,
    Text { first: Option<usize> },
}

#[derive(Clone, Copy)]
pub struct Press {
    word: usize,
    hundredths: u64,
}

#[derive(Clone, Copy)]
pub struct ScrollBar {
    pub x: i32,
    pub top: i32,
    pub bottom: i32,
}

fn insert(text: &mut Vec<u8>, cursor: &mut usize, added: &[u8]) {
    let at = (*cursor).min(text.len());
    let room = MAX_VALUE.saturating_sub(text.len());
    let added: Vec<u8> = added.iter().copied().filter(|byte| matches!(byte, b' '..=b'~')).take(room).collect();
    *cursor = at + added.len();
    text.splice(at..at, added);
}

impl<P: Platform> Browser<P> {
    fn word_at(&mut self, x: i32, y: i32) -> Option<usize> {
        let words = &self.document().positions.words;
        let is_hit = |word: &&crate::document::WordArea| {
            (word.x..word.x + word.width).contains(&x) && (word.y..word.y + word.height).contains(&y)
        };
        words.iter().find(is_hit).map(|word| word.at)
    }

    fn is_on_scroll_bar(&self, x: i32, y: i32) -> bool {
        const REACH: i32 = 4;
        self.bar.is_some_and(|bar| x >= bar.x - REACH && (bar.top..=bar.bottom).contains(&y))
    }

    fn scroll_to(&mut self, y: i32) {
        let Some(bar) = self.bar else { return };
        let track = bar.bottom - bar.top;
        let room = (track - self.thumb(track)).max(1);
        let most = (self.content_height - self.view_height).max(0);
        self.scroll = (i64::from(most) * i64::from((y - bar.top).clamp(0, room)) / i64::from(room)) as i32;
    }

    fn is_second_press(&mut self, word: Option<usize>) -> bool {
        const SOON: u64 = 40;
        let hundredths = self.document().platform.hundredths();
        let last = core::mem::replace(&mut self.last_press, word.map(|word| Press { word, hundredths }));
        last.is_some_and(|last| Some(last.word) == word && hundredths.wrapping_sub(last.hundredths) <= SOON)
    }

    pub fn press(&mut self, x: i32, y: i32) -> Option<ToCopy> {
        self.held = Held::Nothing;
        if self.is_on_scroll_bar(x, y) {
            self.held = Held::ScrollBar;
            self.scroll_to(y);
            return None;
        }
        let word = self.word_at(x, y);
        if self.is_second_press(word)
            && let Some(word) = word
        {
            self.document().marked = Some([word; 2]);
            return self.marked_text();
        }
        self.document().marked = None;
        if y >= BAR && self.link_at(x, y).is_none() {
            self.held = Held::Text { first: word };
        }
        self.click(x, y);
        None
    }

    pub fn drag(&mut self, x: i32, y: i32) {
        match self.held {
            Held::Nothing => {}
            Held::ScrollBar => self.scroll_to(y),
            Held::Text { first } => {
                let Some(word) = self.word_at(x, y) else { return };
                let first = first.unwrap_or(word);
                self.held = Held::Text { first: Some(first) };
                if first != word || self.document().marked.is_some() {
                    self.document().marked = Some([first, word]);
                }
            }
        }
    }

    pub fn release(&mut self) -> Option<ToCopy> {
        let held = core::mem::replace(&mut self.held, Held::Nothing);
        if matches!(held, Held::Text { .. }) { self.marked_text() } else { None }
    }

    fn marked_text(&mut self) -> Option<ToCopy> {
        let document = self.document();
        let [a, b] = document.marked?;
        let mut text = Vec::new();
        for token in document.page.tokens.get(a.min(b)..=a.max(b))? {
            match token {
                Token::Word(word) => {
                    if text.last().is_some_and(|&last| last != b'\n') {
                        text.push(b' ');
                    }
                    text.extend_from_slice(document.page.word(word));
                }
                Token::Break { .. } if text.last().is_some_and(|&last| last != b'\n') => text.push(b'\n'),
                _ => {}
            }
        }
        self.say(b"copied");
        Some(text)
    }

    pub fn turn_wheel(&mut self, turns_up: i32) {
        const LINES: i32 = 3;
        self.scroll = self.scroll.saturating_sub(turns_up.saturating_mul(LINES * LINE)).max(0);
    }

    pub fn copy_link(&mut self, x: i32, y: i32) -> Option<ToCopy> {
        let link = self.link_at(x, y)?;
        let Target::Address(address) = self.document().page.links.get(link)?.clone() else { return None };
        self.say(b"link copied");
        let is_page = !address.starts_with(b"mailto:");
        Some(if is_page { address::follow(&self.document().url, &address) } else { address })
    }

    pub fn paste(&mut self, text: &[u8]) {
        if let Some(id) = self.document().form.focused.clone() {
            let form = &mut self.document().form;
            let mut value = form.value(&id).unwrap_or(b"").to_vec();
            insert(&mut value, &mut form.cursor, text);
            form.set(&id, &value);
            return self.fire_field(&id, b"input");
        }
        let cursor = if let Mode::Address { cursor, is_fresh: false } = self.mode { Some(cursor) } else { None };
        let url = &mut self.document().url;
        if cursor.is_none() {
            url.clear();
        }
        let mut cursor = cursor.unwrap_or(0);
        insert(url, &mut cursor, text);
        self.mode = Mode::Address { cursor, is_fresh: false };
    }
}
