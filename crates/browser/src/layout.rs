use alloc::vec::Vec;

use web::css::Border;

use crate::paint::Painter;
use crate::picture::Pictures;
use crate::style::{Align, Justify, Side, Sides};
use crate::tag::ALL_SIDES;
use crate::token::{Frame, Page, Picture, Token, Word};

pub const GLYPH: i32 = font::WIDTH as i32;
const LINE: i32 = 18;
const DEFAULT_GAP: i32 = 18;
const BORDER_PADDING: i32 = 6;
const RULE_HEIGHT: i32 = 12;
const PICTURE_SPACE: i32 = 6;
const MOST_PICTURE_HEIGHT: i32 = 360;

#[derive(Clone, Copy)]
struct Float {
    top: i32,
    bottom: i32,
    edge: i32,
    side: Side,
}

#[derive(Clone, Copy)]
struct OpenBorder {
    border: Border,
    indent: i32,
    fits_frame: bool,
    x: i32,
    y: i32,
}

#[derive(Clone, Copy, Default)]
struct Column {
    left: i32,
    right: i32,
    border_left: i32,
    border_right: i32,
}

#[derive(Clone, Copy)]
struct OpenFrame {
    frame: Frame,
    outside: Column,
    top: i32,
    background_end: Option<i32>,
    text_end: Option<i32>,
}

#[derive(Clone)]
pub struct Flow<'a> {
    page: &'a Page,
    pictures: &'a Pictures,
    zoom: i32,
    pub x: i32,
    pub y: i32,
    pub line: i32,
    column: Column,
    right_padding: i32,
    flex: usize,
    gap: i32,
    borders: Vec<OpenBorder>,
    frames: Vec<OpenFrame>,
    floats: Vec<Float>,
    is_measuring: bool,
}

fn scaled(size: i32, by: i32, to: i32) -> i32 {
    (i64::from(size) * i64::from(by) / i64::from(to.max(1))) as i32
}

impl Column {
    fn width(self) -> i32 {
        self.right - self.left
    }

    fn inside(self, frame: &Frame) -> Self {
        let available = self.width();
        let edges = Self { border_left: self.left, border_right: self.right, ..self };
        if available <= 0 {
            return edges;
        }
        let padding = frame.padding.left + frame.padding.right;
        let mut width = frame.width;
        if frame.is_border_box {
            width = (width - padding).max(0);
        }
        let mut auto = frame.auto_margins;
        if !auto.any() && frame.max_width > 0 && width == 0 {
            auto = Sides { left: true, right: true };
        }
        let mut solved = (width > 0).then_some(width);
        if frame.max_width > 0 && solved.unwrap_or(available) > frame.max_width {
            solved = Some(frame.max_width);
        }
        let (margin, width) = match solved {
            None => (0, (available - padding).max(0)),
            Some(width) => {
                let slack = available - padding - width;
                let margin = match (auto.left, auto.right) {
                    (true, true) => slack.max(0) / 2,
                    (true, false) => slack,
                    _ => 0,
                };
                (margin, width)
            }
        };
        let border_left = self.left + margin;
        let left = border_left + frame.padding.left;
        Self { left, right: left + width, border_left, border_right: border_left + padding + width }
    }
}

impl Frame {
    fn content_height(&self, height: i32) -> i32 {
        let padding = if self.is_border_box { self.padding.top + self.padding.bottom } else { 0 };
        (height - padding).max(0)
    }

    fn clipped_height(&self) -> Option<i32> {
        let height = match (self.height, self.max_height) {
            (0, most) => most,
            (height, 0) => height,
            (height, most) => height.min(most),
        };
        Some(height.max(self.min_height)).filter(|&height| self.clips && height > 0)
    }

    fn solve_height(&self, natural: i32) -> i32 {
        let mut height = if self.height > 0 { self.content_height(self.height) } else { natural };
        if self.max_height > 0 {
            height = height.min(self.content_height(self.max_height));
        }
        if self.min_height > 0 {
            height = height.max(self.content_height(self.min_height));
        }
        height
    }
}

impl<'a> Flow<'a> {
    pub fn new(page: &'a Page, pictures: &'a Pictures, zoom: i32, left: i32, right: i32, top: i32) -> Self {
        Self {
            page,
            pictures,
            zoom,
            x: left,
            y: top,
            line: LINE,
            column: Column { left, right, ..Column::default() },
            right_padding: 0,
            flex: 0,
            gap: DEFAULT_GAP,
            borders: Vec::new(),
            frames: Vec::new(),
            floats: Vec::new(),
            is_measuring: false,
        }
    }

    fn left_at(&self, y: i32, height: i32) -> i32 {
        let near = self.floats.iter().filter(|float| float.side == Side::Left && float.overlaps(y, height));
        near.map(|float| float.edge).fold(self.column.left, i32::max)
    }

    fn right_at(&self, y: i32, height: i32) -> i32 {
        let near = self.floats.iter().filter(|float| float.side == Side::Right && float.overlaps(y, height));
        near.map(|float| float.edge).fold(self.column.right, i32::min)
    }

    fn start_line(&mut self) {
        self.line = LINE;
        self.x = if self.is_measuring { self.column.left } else { self.left_at(self.y, self.line) };
    }

    fn end_line(&mut self) {
        self.y += self.line;
        self.line = LINE;
        self.x = self.column.left;
    }

    fn end_started_line(&mut self) {
        if self.x > self.column.left {
            self.end_line();
        }
    }

    pub fn run(&mut self, painter: &mut Painter) {
        let page = self.page;
        for (at, token) in page.tokens.iter().enumerate() {
            self.step(at, token, Some(painter));
        }
    }

    fn step(&mut self, at: usize, token: &Token, painter: Option<&mut Painter>) {
        match token {
            Token::Word(word) => self.word(at, word, painter),
            Token::Break { .. } if self.flex > 0 => {
                if self.x > self.column.left {
                    self.x += self.gap;
                }
            }
            Token::Break { is_paragraph, margin } => {
                self.y += self.line + if *is_paragraph { 8 } else { 0 } + margin;
                self.start_line();
            }
            Token::Rule => {
                self.y += self.line;
                if let Some(painter) = painter {
                    painter.rule(self.column.left, self.y + 4, self.column.width());
                }
                self.y += RULE_HEIGHT;
                self.x = self.column.left;
                self.line = LINE;
            }
            Token::Picture(picture) => self.picture(at, picture, painter),
            Token::BorderOpen { border, indent, fits_frame } => {
                self.borders.push(OpenBorder {
                    border: *border,
                    indent: *indent,
                    fits_frame: *fits_frame,
                    x: self.x,
                    y: self.y,
                });
                if border.sides == ALL_SIDES {
                    self.right_padding += BORDER_PADDING;
                }
            }
            Token::BorderClose { padding_bottom } => self.close_border(*padding_bottom, painter),
            Token::FlexOpen { gap, justify } => self.open_flex(at, *gap, *justify),
            Token::FlexClose => {
                self.flex = self.flex.saturating_sub(1);
                self.end_line();
            }
            Token::FrameOpen(frame) => self.open_frame(frame),
            Token::FrameClose => self.close_frame(),
            Token::BackgroundOpen { color, fits_frame } => {
                if let Some(painter) = painter {
                    self.background(at, *color, *fits_frame, painter);
                }
            }
            Token::BackgroundClose => {}
        }
    }

    fn background(&self, at: usize, color: u32, fits_frame: bool, painter: &mut Painter) {
        let mut measured = Self { is_measuring: true, ..self.clone() };
        let mut depth = 1;
        for (at, token) in self.page.tokens.iter().enumerate().skip(at + 1) {
            match token {
                Token::BackgroundOpen { .. } => depth += 1,
                Token::BackgroundClose => depth -= 1,
                _ => measured.step(at, token, None),
            }
            if depth == 0 {
                break;
            }
        }
        let bottom = measured.y + measured.line;
        let (left, right, above) = match self.frames.last().filter(|_| fits_frame) {
            Some(open) => (self.column.border_left, self.column.border_right, open.frame.padding.top),
            None => (self.column.left, self.column.right, 0),
        };
        painter.background(left, right, self.y, above, bottom, color);
    }

    fn close_border(&mut self, padding_bottom: i32, painter: Option<&mut Painter>) {
        let Some(open) = self.borders.pop() else { return };
        if open.border.sides == ALL_SIDES {
            self.right_padding -= BORDER_PADDING;
        }
        let Some(painter) = painter else { return };
        let (top, mut bottom) = (open.y - 4, self.y + self.line + 3);
        let (mut left, mut right) = (self.column.left + open.indent, self.column.right);
        if open.fits_frame && !self.frames.is_empty() {
            (left, right) = (self.column.border_left, self.column.border_right);
            bottom += padding_bottom;
        }
        if self.y == open.y {
            left = left.max(open.x - BORDER_PADDING);
            right = self.x + BORDER_PADDING;
        }
        painter.border(&open.border, left..right, top..bottom);
    }

    fn flex_width(&self, at: usize) -> (i32, i32) {
        let (mut width, mut breaks, mut depth) = (0, 0, 1);
        for token in &self.page.tokens[at + 1..] {
            match token {
                Token::FlexOpen { .. } => depth += 1,
                Token::FlexClose => depth -= 1,
                Token::Word(word) if depth == 1 => width += (word.len as i32 + 1) * GLYPH * self.zoom,
                Token::Break { .. } if depth == 1 => breaks += 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        (width, breaks)
    }

    fn open_flex(&mut self, at: usize, gap: i32, justify: Option<Justify>) {
        self.end_started_line();
        self.flex += 1;
        self.gap = if gap > 0 { gap } else { DEFAULT_GAP };
        let Some(justify) = justify.filter(|_| !self.is_measuring) else { return };
        let (width, breaks) = self.flex_width(at);
        let available = self.column.width();
        if justify == Justify::Between {
            if breaks > 0 && width < available {
                self.gap = (available - width) / breaks;
            }
            return;
        }
        let slack = available - width - breaks * self.gap;
        if slack > 0 && slack < available {
            self.x = self.column.left + if justify == Justify::Center { slack / 2 } else { slack };
        }
    }

    fn open_frame(&mut self, frame: &Frame) {
        if frame.clear.any() && !self.is_measuring {
            let cleared = self.floats.iter().filter(|float| frame.clear.has(float.side)).map(|float| float.bottom);
            let below = cleared.fold(self.y, i32::max);
            if below > self.y {
                self.y = below;
                self.x = self.column.left;
                self.line = LINE;
            }
        }
        self.end_started_line();
        let outside = self.column;
        self.column = outside.inside(frame);
        self.y += frame.padding.top;
        let below = |height: i32| self.y + frame.content_height(height);
        self.frames.push(OpenFrame {
            frame: *frame,
            outside,
            top: self.y,
            background_end: (frame.max_height > 0).then(|| below(frame.max_height)),
            text_end: frame.clipped_height().map(below),
        });
        self.x = self.column.left;
    }

    fn close_frame(&mut self) {
        let Some(OpenFrame { frame, outside, top, .. }) = self.frames.pop() else { return };
        self.y += self.line + frame.padding.bottom;
        if frame.height > 0 || frame.min_height > 0 || frame.max_height > 0 {
            let natural = (self.y - frame.padding.bottom - top).max(0);
            let bottom = top + frame.solve_height(natural) + frame.padding.bottom;
            if self.y < bottom || frame.max_height > 0 {
                self.y = bottom;
            }
        }
        self.column = outside;
        self.x = self.column.left;
        self.line = if self.is_measuring { 0 } else { LINE };
    }

    fn picture_size(&self, picture: &Picture, width: i32, height: i32) -> (i32, i32) {
        let (mut shown_width, mut shown_height) = match (picture.width, picture.height) {
            (0, 0) => (width, height),
            (wanted, 0) => (wanted, scaled(wanted, height, width)),
            (0, wanted) => (scaled(wanted, width, height), wanted),
            size => size,
        };
        let most = self.column.width();
        if shown_width > most && shown_width > 0 {
            shown_height = scaled(shown_height, most, shown_width);
            shown_width = most;
        }
        if shown_height > MOST_PICTURE_HEIGHT {
            shown_width = scaled(shown_width, MOST_PICTURE_HEIGHT, shown_height);
            shown_height = MOST_PICTURE_HEIGHT;
        }
        (shown_width, shown_height)
    }

    fn picture(&mut self, at: usize, picture: &Picture, painter: Option<&mut Painter>) {
        let Some(image) = self.pictures.get(picture.slot) else { return };
        let (width, height) = self.picture_size(picture, image.width as i32, image.height as i32);
        let float = picture.float.filter(|_| !self.is_measuring);
        if float.is_none() && self.x > self.column.left {
            self.y += self.line;
            self.x = self.column.left;
        }
        let slack = (self.column.width() - width).max(0);
        let x = match float {
            Some(Side::Left) => self.left_at(self.y, height),
            Some(Side::Right) => (self.right_at(self.y, height) - width).max(self.column.left),
            None => {
                self.column.left
                    + match picture.align {
                        Some(Align::Center) => slack / 2,
                        Some(Align::Right) => slack,
                        None => 0,
                    }
            }
        };
        if let Some(side) = float {
            let edge = if side == Side::Left { x + width + PICTURE_SPACE } else { x - PICTURE_SPACE };
            self.floats.push(Float { top: self.y, bottom: self.y + height + 4, edge, side });
        }
        if let Some(painter) = painter {
            painter.token_at(at, self.y);
            painter.image(image, x, self.y, width, height);
        }
        if float.is_some() {
            self.x = self.left_at(self.y, self.line);
        } else {
            self.y += height + PICTURE_SPACE;
            self.x = self.column.left;
            self.line = LINE;
        }
    }

    fn word_size(&self, word: &Word) -> (i32, i32, i32) {
        let own = i32::from(word.paint.scale);
        let scale = if own > 0 { own } else { word.look.scale() } * self.zoom;
        let line = match (word.paint.line_height, own) {
            (0, 0) => word.look.line_height(),
            (0, own) => 16 * own + 2,
            (line, _) => line,
        };
        let width = (word.len as i32).saturating_mul(GLYPH * scale).min(self.column.width());
        (width, line * self.zoom, scale)
    }

    fn word(&mut self, at: usize, word: &Word, painter: Option<&mut Painter>) {
        let (width, line, scale) = self.word_size(word);
        let left = self.left_at(self.y, self.line);
        self.x = self.x.max(left);
        if self.x + width > self.right_at(self.y, self.line) - self.right_padding && self.x > left {
            self.y += self.line;
            self.line = LINE;
            self.x = self.left_at(self.y, self.line);
        }
        self.line = self.line.max(line);
        if self.x == self.column.left && !self.is_measuring {
            self.x = self.line_start(at, word);
        }
        if let Some(painter) = painter {
            let end = |end: fn(&OpenFrame) -> Option<i32>| self.frames.iter().filter_map(end).min();
            let hides_background = end(|open| open.background_end).is_some_and(|end| self.y + line > end);
            let is_clipped = end(|open| open.text_end).is_some_and(|end| self.y + line > end);
            let most = if is_clipped { 0 } else { ((self.column.right - self.x) / (GLYPH * scale)).max(0) as usize };
            let shown = crate::paint::ShownWord {
                at,
                x: self.x,
                y: self.y,
                line,
                scale,
                len: word.len.min(most),
                hides_background,
            };
            painter.word(self.page, word, &shown);
        }
        self.x += width + GLYPH * scale;
    }

    fn line_start(&self, at: usize, word: &Word) -> i32 {
        let left = self.column.left;
        let start = left + word.paint.indent.min(self.column.width() - GLYPH * 4).max(0);
        let Some(align) = word.paint.align else { return start };
        let available = self.column.right - start;
        let (mut next, mut end) = (start, start);
        for token in &self.page.tokens[at..] {
            let Token::Word(word) = token else { break };
            let (width, _, scale) = self.word_size(word);
            let width = width.min(available);
            if next + width > self.column.right - self.right_padding && next > start {
                break;
            }
            end = next + width;
            next = end + GLYPH * scale;
        }
        let slack = (available - (end - start)).max(0);
        start + if align == Align::Center { slack / 2 } else { slack }
    }
}

impl Float {
    fn overlaps(&self, y: i32, height: i32) -> bool {
        y < self.bottom && y + height > self.top
    }
}
