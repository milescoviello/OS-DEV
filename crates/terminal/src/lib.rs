#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod colors;
pub mod editor;
mod escape;
pub mod keys;
pub mod mouse;
mod screen;
mod view;

use alloc::collections::VecDeque;
use alloc::vec::Vec;

pub const MOST_COLUMNS: usize = 240;
pub const MOST_LINES: usize = 90;
pub const USUAL_SIZE: (usize, usize) = (80, 24);
const FEWEST: (i32, i32) = (24, 6);
const MOST_KEPT: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub glyph: u8,
    pub color: u8,
    pub background: Option<u8>,
}

type Line = [Cell; MOST_COLUMNS];

const BLANK: Cell = Cell { glyph: b' ', color: 0, background: None };

#[derive(Clone, Copy)]
struct Pen {
    color: u8,
    background: Option<u8>,
    is_bold: bool,
    is_inverted: bool,
}

const USUAL_PEN: Pen = Pen { color: 0, background: None, is_bold: false, is_inverted: false };

#[derive(Clone, Copy)]
struct Place {
    x: usize,
    y: usize,
    pen: Pen,
}

/// What a full-screen program covers and leaves behind when it ends.
struct Covered {
    cells: Vec<Cell>,
    place: Place,
    region: Region,
    kept_count: usize,
    lines_back: usize,
}

type Region = Option<(usize, usize)>;

pub struct Terminal {
    cells: Vec<Cell>,
    columns: usize,
    lines: usize,
    at: Place,
    wraps_next: bool,
    region: Region,
    saved: Option<Place>,
    covered: Option<Covered>,
    kept: VecDeque<Line>,
    kept_count: usize,
    lines_back: usize,
    never_wraps: bool,
    marks_pastes: bool,
    hides_caret: bool,
    mouse: mouse::Wishes,
    parser: escape::Parser,
    selection: Option<view::Selection>,
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new()
    }
}

impl Terminal {
    pub const fn new() -> Self {
        Self {
            cells: Vec::new(),
            columns: USUAL_SIZE.0,
            lines: USUAL_SIZE.1,
            at: Place { x: 0, y: 0, pen: USUAL_PEN },
            wraps_next: false,
            region: None,
            saved: None,
            covered: None,
            kept: VecDeque::new(),
            kept_count: 0,
            lines_back: 0,
            never_wraps: false,
            marks_pastes: false,
            hides_caret: false,
            mouse: mouse::Wishes::NONE,
            parser: escape::Parser::new(),
            selection: None,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.columns, self.lines)
    }

    pub fn resize(&mut self, columns: i32, lines: i32) -> bool {
        let size =
            (columns.clamp(FEWEST.0, MOST_COLUMNS as i32) as usize, lines.clamp(FEWEST.1, MOST_LINES as i32) as usize);
        if size == self.size() {
            return false;
        }
        (self.columns, self.lines) = size;
        self.stay_inside();
        true
    }

    pub fn set_color(&mut self, color: u8) {
        self.at.pen.color = color & 15;
    }

    pub fn color(&self) -> u8 {
        self.at.pen.color
    }

    pub fn hides_caret(&self) -> bool {
        self.hides_caret
    }

    pub fn hide_caret(&mut self, hides: bool) {
        self.hides_caret = hides;
    }

    pub fn has_covered_screen(&self) -> bool {
        self.covered.is_some()
    }

    pub fn marks_pastes(&self) -> bool {
        self.marks_pastes
    }
}
