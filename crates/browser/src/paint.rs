use core::ops::Range;

use image::Image;
use web::css::Border;

use crate::document::{LinkArea, Positions, WordArea};
use crate::layout::GLYPH;
use crate::style::{Look, Underline};
use crate::surface::Surface;
use crate::token::{Page, Word};
use crate::value::contains;

const MAX_AREAS: usize = 1024;
const MAX_WORDS: usize = 8192;
const MOST_WORD: usize = 71;
const TOP: u8 = 1;
const RIGHT: u8 = 2;
const BOTTOM: u8 = 4;
const LEFT: u8 = 8;
const RULE_COLOR: u32 = 0xC8_CED8;
const MARKED: u32 = 0xFF_F080;
const SELECTED: u32 = 0xFF_E9A8;
const SELECTED_BORDER: u32 = 0xC0_8000;
const FOUND: u32 = 0x7F_C0FF;
const MATCHING: u32 = 0xCD_E8FF;
const CHOSEN: u32 = 0xA8_CCFF;

pub struct ShownWord {
    pub at: usize,
    pub x: i32,
    pub y: i32,
    pub line: i32,
    pub scale: i32,
    pub len: usize,
    pub hides_background: bool,
}

pub struct Painter<'a, 'b> {
    pub surface: &'a mut Surface<'b>,
    pub positions: &'a mut Positions,
    pub top: i32,
    pub bottom: i32,
    pub scroll: i32,
    pub color: Option<u32>,
    pub background: u32,
    pub selected: Option<usize>,
    pub found: Option<usize>,
    pub marked: Option<[usize; 2]>,
    pub query: &'a [u8],
}

fn on_white(pixel: [u8; 4]) -> u32 {
    let [red, green, blue, alpha] = pixel.map(u32::from);
    let blend = |color: u32| (color * alpha + 255 * (255 - alpha)) / 255;
    blend(red) << 16 | blend(green) << 8 | blend(blue)
}

impl Painter<'_, '_> {
    fn shows(&self, y: i32) -> bool {
        (self.top..=self.bottom).contains(&y)
    }

    fn page_position(&self, y: i32) -> i32 {
        y - (self.top - self.scroll)
    }

    pub fn token_at(&mut self, at: usize, y: i32) {
        let position = self.page_position(y);
        if let Some(known) = self.positions.tokens.get_mut(at) {
            *known = position;
        }
    }

    pub fn rule(&mut self, x: i32, y: i32, width: i32) {
        if self.shows(y) {
            self.surface.fill(x, y, width, 1, RULE_COLOR);
        }
    }

    pub fn background(&mut self, left: i32, right: i32, top: i32, above: i32, bottom: i32, color: u32) {
        let top = (top.max(self.top) - above).max(self.top);
        self.surface.fill(left, top, (right - left).max(0), (bottom.min(self.bottom) - top).max(0), color);
    }

    pub fn border(&mut self, border: &Border, x: Range<i32>, y: Range<i32>) {
        let thickness = i32::from(border.width);
        let (from, to) = (y.start.max(self.top), y.end.min(self.bottom));
        let has = |side| border.sides & side != 0;
        for (side, x) in [(LEFT, x.start), (RIGHT, x.end - thickness)] {
            if has(side) {
                self.surface.fill(x, from, thickness, (to - from).max(0), border.color);
            }
        }
        for (side, y) in [(TOP, y.start), (BOTTOM, y.end - thickness)] {
            if has(side) && self.shows(y) {
                self.surface.fill(x.start, y, (x.end - x.start).max(0), thickness, border.color);
            }
        }
    }

    pub fn image(&mut self, image: &Image, x: i32, y: i32, width: i32, height: i32) {
        self.frame(image, &image.rgba, x..x + width, y..y + height);
    }

    pub fn frame(&mut self, image: &Image, rgba: &[u8], x: Range<i32>, y: Range<i32>) {
        let (width, height) = (x.end - x.start, y.end - y.start);
        if image.width == 0 || image.height == 0 || width <= 0 || height <= 0 {
            return;
        }
        let (x, y) = (x.start, y.start);
        let pixels = rgba.as_chunks::<4>().0;
        let nearest = |at: i32, size: usize, shown: i32| at as usize * size / shown as usize;
        for row in (0..height).filter(|row| (self.top..self.bottom).contains(&(y + row))) {
            let from = &pixels[nearest(row, image.height, height) * image.width..];
            self.surface.row(x, y + row, (0..width).map(|at| on_white(from[nearest(at, image.width, width)])));
        }
    }

    fn word_colors(&self, page: &Page, word: &Word, shown: &ShownWord) -> (u32, u32) {
        let own = if word.look == Look::Normal { self.color } else { None };
        let color = word.paint.color.or(own).unwrap_or(word.look.color());
        let plain = if word.look == Look::Marked { MARKED } else { self.background };
        let background = match word.paint.background {
            Some(background) if background.fills_block && shown.hides_background => self.background,
            Some(background) => background.color,
            None => plain,
        };
        let is_match = || self.found.is_some() && !self.query.is_empty() && contains(page.word(word), self.query);
        let is_chosen = self.marked.is_some_and(|[a, b]| (a.min(b)..=a.max(b)).contains(&shown.at));
        let background = match word.link {
            _ if is_chosen => CHOSEN,
            Some(link) if word.look == Look::Link && self.selected == Some(link) => SELECTED,
            _ if self.found == Some(shown.at) => FOUND,
            _ if is_match() => MATCHING,
            _ => background,
        };
        (color, background)
    }

    pub fn word(&mut self, page: &Page, word: &Word, shown: &ShownWord) {
        let &ShownWord { x, y, scale, line, .. } = shown;
        let link = word.link.filter(|_| word.look == Look::Link);
        self.token_at(shown.at, y);
        if let Some(link) = link {
            let position = self.page_position(y);
            if let Some(known) = self.positions.links.get_mut(link) {
                *known = Some(position);
            }
        }
        if y < self.top || y + line > self.bottom + 2 {
            return;
        }
        let (color, background) = self.word_colors(page, word, shown);
        let text = &page.word(word)[..shown.len.min(MOST_WORD)];
        let width = shown.len as i32 * GLYPH * scale;
        if self.positions.words.len() < MAX_WORDS {
            self.positions.words.push(WordArea { x, y, width, height: line, at: shown.at });
        }
        let shift = match word.look {
            Look::Below => 5,
            Look::Above => -4,
            _ => 0,
        };
        self.surface.text(x, y + shift, text, color, (scale == 1).then_some(background), scale);
        if word.look == Look::Bold {
            self.surface.text(x + 1, y, text, color, None, scale);
        }
        if word.look == Look::Struck {
            self.surface.fill(x, y + 7, width, 1, color);
        }
        let is_link = word.look == Look::Link;
        if word.paint.underline.map_or(is_link, |underline| underline == Underline::Line) {
            self.surface.fill(x, y + 15, width, 1, color);
        }
        let Some(link) = link else { return };
        if self.selected == Some(link) {
            self.surface.outline(x - 1, y - 1, width + 2, line, SELECTED_BORDER);
        }
        if self.positions.areas.len() < MAX_AREAS {
            self.positions.areas.push(LinkArea { x, y, width, height: line, link });
        }
    }
}
