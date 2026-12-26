use alloc::vec::Vec;
use core::ops::Range;

use image::Image;

use crate::form::Form;
use crate::parse::{Parser, Settings};
use crate::picture::Pictures;
use crate::platform::Platform;
use crate::style::Look;
use crate::token::Paint;
use crate::token::{Page, Token, Word};
use crate::value::Viewport;

pub const MAX_HTML: usize = 1 << 20;

#[derive(Clone, Copy)]
pub struct LinkArea {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub link: usize,
}

#[derive(Clone, Copy)]
pub struct WordArea {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub at: usize,
}

#[derive(Default)]
pub struct Positions {
    pub tokens: Vec<i32>,
    pub links: Vec<Option<i32>>,
    pub areas: Vec<LinkArea>,
    pub words: Vec<WordArea>,
}

pub struct Movie {
    pub image: Image,
    pub delays: Vec<i32>,
    pub current: usize,
    pub since: u64,
}

impl Movie {
    pub fn frame(&self) -> &[u8] {
        let len = self.image.width * self.image.height * 4;
        &self.image.rgba[self.current * len..][..len]
    }
}

pub struct Document<P> {
    pub platform: P,
    pub url: Vec<u8>,
    pub html: Vec<u8>,
    pub body: Range<usize>,
    pub page: Page,
    pub form: Form,
    pub pictures: Pictures,
    pub movie: Option<Movie>,
    pub open_details: Vec<Option<bool>>,
    pub viewport: Viewport,
    pub is_reader: bool,
    pub is_loading: bool,
    pub stored: Vec<(Vec<u8>, Vec<u8>)>,
    pub script_title: Option<Vec<u8>>,
    pub written: Vec<u8>,
    pub selected: Option<usize>,
    pub found: Option<usize>,
    pub marked: Option<[usize; 2]>,
    pub shows_source: bool,
    pub positions: Positions,
}

impl<P: Platform> Document<P> {
    pub fn new(platform: P) -> Self {
        Self {
            platform,
            url: Vec::new(),
            html: Vec::new(),
            body: 0..0,
            page: Page::default(),
            form: Form::default(),
            pictures: Pictures::default(),
            movie: None,
            open_details: Vec::new(),
            viewport: Viewport { width: 980, height: 700 },
            is_reader: true,
            is_loading: false,
            stored: Vec::new(),
            script_title: None,
            written: Vec::new(),
            selected: None,
            found: None,
            marked: None,
            shows_source: false,
            positions: Positions::default(),
        }
    }

    pub fn leave(&mut self) {
        self.body = 0..0;
        self.stored.clear();
        self.form = Form::default();
        self.script_title = None;
        self.open_details.clear();
    }

    pub fn body(&self) -> &[u8] {
        &self.html[self.body.clone()]
    }

    fn reset(&mut self) {
        self.movie = None;
        self.selected = None;
        self.found = None;
        self.marked = None;
        self.shows_source = false;
        self.positions.links.clear();
    }

    pub fn clear(&mut self) {
        self.page = Page::default();
        self.positions.areas.clear();
    }

    pub fn parse(&mut self) {
        self.reset();
        let settings = Settings {
            viewport: self.viewport,
            is_reader: self.is_reader,
            is_loading: self.is_loading,
            open_details: &mut self.open_details,
        };
        let body = &self.html[self.body.clone()];
        self.page = Parser::new(body, &mut self.form, &mut self.pictures, &mut self.platform, settings).parse();
    }

    pub fn show_html(&mut self, html: Vec<u8>) {
        self.html = html;
        self.html.truncate(MAX_HTML);
        self.body = 0..self.html.len();
        self.parse();
    }

    pub fn show_text(&mut self, text: Vec<u8>) {
        self.reset();
        self.pictures.start();
        let mut page = Page::default();
        let mut lines = 0;
        for (at, line) in text.split(|&byte| byte == b'\n').enumerate() {
            if at > 0 {
                lines += 1;
                match page.tokens.last_mut() {
                    Some(Token::Word(_)) => page.push(Token::Break { is_paragraph: lines >= 2, margin: 0 }),
                    Some(Token::Break { is_paragraph, .. }) => *is_paragraph |= lines >= 2,
                    _ => {}
                }
            }
            for word in line.split(|byte| matches!(byte, b' ' | b'\t' | b'\r')).filter(|word| !word.is_empty()) {
                lines = 0;
                let start = page.text.len();
                page.add_text(word);
                let len = page.text.len() - start;
                if len > 0 {
                    let paint = Paint::default();
                    page.push(Token::Word(Word { start, len, link: None, look: Look::Normal, paint }));
                }
            }
        }
        self.page = page;
        self.html = text;
    }

    pub fn show_movie(&mut self, image: Image, delays: Vec<i32>) {
        self.reset();
        self.pictures.start();
        self.clear();
        self.movie = Some(Movie { image, delays, current: 0, since: self.platform.hundredths() });
    }

    pub fn replace(&mut self, range: Range<usize>, with: &[u8]) {
        if self.html.len() - range.len() + with.len() > MAX_HTML {
            return;
        }
        let range = self.body.start + range.start..self.body.start + range.end;
        self.body.end = self.body.end - range.len() + with.len();
        self.html.splice(range, with.iter().copied());
        self.parse();
    }

    pub fn take_written(&mut self) -> bool {
        let written = core::mem::take(&mut self.written);
        if written.is_empty() || self.body.end + written.len() > MAX_HTML {
            return false;
        }
        self.html.truncate(self.body.end);
        self.html.extend(written);
        self.body.end = self.html.len();
        self.parse();
        true
    }

    pub fn title(&self) -> &[u8] {
        match &self.script_title {
            Some(title) if !title.is_empty() => title,
            _ if self.page.title.is_empty() => b"Browser",
            _ => &self.page.title,
        }
    }
}
