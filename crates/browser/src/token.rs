use alloc::vec::Vec;

use web::css::Border;

use crate::style::{Align, BoxStyle, Justify, Look, Padding, Side, Sides, Underline};

pub const MAX_TOKENS: usize = 22_000;
pub const MAX_TEXT: usize = 192 << 10;
const MAX_LINKS: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Background {
    pub color: u32,
    pub fills_block: bool,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Paint {
    pub color: Option<u32>,
    pub underline: Option<Underline>,
    pub background: Option<Background>,
    pub align: Option<Align>,
    pub scale: u8,
    pub line_height: i32,
    pub indent: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Word {
    pub start: usize,
    pub len: usize,
    pub link: Option<usize>,
    pub look: Look,
    pub paint: Paint,
}

#[derive(Clone, Copy, Debug)]
pub struct Picture {
    pub slot: usize,
    pub width: i32,
    pub height: i32,
    pub float: Option<Side>,
    pub align: Option<Align>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Frame {
    pub width: i32,
    pub max_width: i32,
    pub auto_margins: Sides,
    pub is_border_box: bool,
    pub clear: Sides,
    pub padding: Padding,
    pub height: i32,
    pub min_height: i32,
    pub max_height: i32,
    pub clips: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Token {
    Word(Word),
    Break { is_paragraph: bool, margin: i32 },
    Rule,
    Picture(Picture),
    BorderOpen { border: Border, indent: i32, fits_frame: bool },
    BorderClose { padding_bottom: i32 },
    FlexOpen { gap: i32, justify: Option<Justify> },
    FlexClose,
    FrameOpen(Frame),
    FrameClose,
    BackgroundOpen { color: u32, fits_frame: bool },
    BackgroundClose,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    Address(Vec<u8>),
    Script(Vec<u8>),
    Event(Vec<u8>),
    Field(Vec<u8>),
    Check(Vec<u8>),
    Select(Vec<u8>),
    Details(usize),
    Submit { form: Option<usize>, action: Vec<u8> },
}

impl Target {
    pub fn describe(&self) -> Vec<u8> {
        let number = |number: usize| alloc::format!("{number}").into_bytes();
        match self {
            Self::Address(address) => address.clone(),
            Self::Script(code) => [b"javascript:", code.as_slice()].concat(),
            Self::Event(id) => [b"event:", id.as_slice()].concat(),
            Self::Field(id) => [b"input:", id.as_slice()].concat(),
            Self::Check(id) => [b"check:", id.as_slice()].concat(),
            Self::Select(id) => [b"selcyc:", id.as_slice()].concat(),
            Self::Details(index) => [b"det:", number(*index).as_slice()].concat(),
            Self::Submit { form, action } => {
                let form = form.map_or(b"-1".to_vec(), number);
                [b"submit:", form.as_slice(), b":", action].concat()
            }
        }
    }
}

#[derive(Default)]
pub struct Page {
    pub text: Vec<u8>,
    pub tokens: Vec<Token>,
    pub links: Vec<Target>,
    pub anchors: Vec<(Vec<u8>, usize)>,
    pub title: Vec<u8>,
    pub scripts: Vec<u8>,
    pub sheet: crate::sheet::Sheet,
}

impl Page {
    pub fn word(&self, word: &Word) -> &[u8] {
        &self.text[word.start..word.start + word.len]
    }

    pub fn push(&mut self, token: Token) {
        if self.tokens.len() < MAX_TOKENS {
            self.tokens.push(token);
        }
    }

    pub fn add_text(&mut self, text: &[u8]) {
        let room = MAX_TEXT - self.text.len();
        self.text.extend_from_slice(&text[..text.len().min(room)]);
    }

    pub fn add_link(&mut self, target: Target) -> Option<usize> {
        if self.links.len() >= MAX_LINKS {
            return None;
        }
        self.links.push(target);
        Some(self.links.len() - 1)
    }
}

pub fn frame(style: &crate::style::Style, more: &BoxStyle) -> Option<Frame> {
    let is_needed = style.max_width > 0
        || style.width > 0
        || style.auto_margins.any()
        || style.padding != Padding::default()
        || more.is_border_box
        || style.height > 0
        || more.min_height > 0
        || more.max_height > 0
        || more.clear.any();
    is_needed.then_some(Frame {
        width: style.width,
        max_width: style.max_width,
        auto_margins: style.auto_margins,
        is_border_box: more.is_border_box,
        clear: more.clear,
        padding: style.padding,
        height: style.height,
        min_height: more.min_height,
        max_height: more.max_height,
        clips: more.clips,
    })
}
