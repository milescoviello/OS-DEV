use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::{HEIGHT, WIDTH};

const DOTS: u16 = 456;
const DRAWING_FROM: u16 = 80;
const DRAWING_TO: u16 = 252;
const LAST_LINE: u8 = 153;
const LAST_LINE_IS_0_FROM: u16 = 4;
const SPRITES_ON_A_LINE: usize = 10;

const IS_ON: u8 = 0x80;
const WINDOW_MAP: u8 = 0x40;
const HAS_WINDOW: u8 = 0x20;
const FIRST_TILES: u8 = 0x10;
const BACKGROUND_MAP: u8 = 0x08;
const TALL_SPRITES: u8 = 0x04;
const HAS_SPRITES: u8 = 0x02;
const HAS_BACKGROUND: u8 = 0x01;

const TELLS_LINE: u8 = 0x40;

const BEHIND: u8 = 0x80;
const FLIPPED_DOWN: u8 = 0x40;
const FLIPPED_ACROSS: u8 = 0x20;
const SECOND_COLORS: u8 = 0x10;

const COLORS: [u32; 4] = [0x9BBC0F, 0x8BAC0F, 0x306230, 0x0F380F];

pub const BLANK_INTERRUPT: u8 = 0x01;
pub const STATUS_INTERRUPT: u8 = 0x02;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Mode {
    LineEnd,
    Blank,
    FindingSprites,
    Drawing,
}

pub struct Screen {
    pub memory: Box<[u8; 0x2000]>,
    pub sprites: [u8; 160],
    control: u8,
    status: u8,
    scroll: [u8; 2],
    line_to_tell: u8,
    colors: [u8; 3],
    window: [u8; 2],
    line: u8,
    dot: u16,
    change_at: u16,
    mode: Mode,
    has_window_begun: bool,
    window_line: u8,
    had_status: bool,
    pub frames: u64,
    pub pixels: Vec<u32>,
}

impl Screen {
    pub fn new() -> Self {
        Self {
            memory: Box::new([0; 0x2000]),
            sprites: [0; 160],
            control: 0x91,
            status: 0,
            scroll: [0; 2],
            line_to_tell: 0,
            colors: [0xFC, 0xFF, 0xFF],
            window: [0; 2],
            line: 0,
            dot: 0,
            change_at: DRAWING_FROM,
            mode: Mode::FindingSprites,
            has_window_begun: false,
            window_line: 0,
            had_status: false,
            frames: 0,
            pixels: alloc::vec![COLORS[0]; WIDTH * HEIGHT],
        }
    }

    pub fn is_on(&self) -> bool {
        self.control & IS_ON != 0
    }

    fn shown_line(&self) -> u8 {
        if self.line == LAST_LINE && self.dot >= LAST_LINE_IS_0_FROM { 0 } else { self.line }
    }

    pub fn read(&self, register: u8) -> u8 {
        match register {
            0x40 => self.control,
            0x41 => {
                let is_told_line = self.is_on() && self.shown_line() == self.line_to_tell;
                let mode = if self.is_on() { self.mode as u8 } else { 0 };
                0x80 | self.status | u8::from(is_told_line) << 2 | mode
            }
            0x42 | 0x43 => self.scroll[usize::from(register & 1)],
            0x44 => self.shown_line(),
            0x45 => self.line_to_tell,
            0x47..=0x49 => self.colors[usize::from(register - 0x47)],
            0x4A | 0x4B => self.window[usize::from(register & 1)],
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, register: u8, value: u8) {
        match register {
            0x40 => self.control(value),
            0x41 => self.status = value & 0x78,
            0x42 | 0x43 => self.scroll[usize::from(register & 1)] = value,
            0x45 => self.line_to_tell = value,
            0x47..=0x49 => self.colors[usize::from(register - 0x47)] = value,
            0x4A | 0x4B => self.window[usize::from(register & 1)] = value,
            _ => {}
        }
    }

    fn control(&mut self, value: u8) {
        let was_on = self.is_on();
        self.control = value;
        if was_on && !self.is_on() {
            (self.line, self.dot, self.mode) = (0, 0, Mode::LineEnd);
            self.pixels.fill(COLORS[0]);
        } else if !was_on && self.is_on() {
            (self.dot, self.change_at, self.mode) = (4, DRAWING_FROM, Mode::FindingSprites);
            (self.has_window_begun, self.window_line) = (false, 0);
        }
    }

    fn has_status(&self) -> bool {
        let tells_mode = self.mode != Mode::Drawing && self.status >> (self.mode as u8) & 0x08 != 0;
        tells_mode || self.status & TELLS_LINE != 0 && self.shown_line() == self.line_to_tell
    }

    pub fn clocks_to_change(&self) -> u32 {
        if self.is_on() { u32::from(self.change_at - self.dot) } else { u32::MAX }
    }

    pub fn pass(&mut self, clocks: u32) -> u8 {
        if !self.is_on() {
            return 0;
        }
        self.dot += clocks as u16;
        let is_blank = self.dot >= self.change_at && self.change_mode();
        (u8::from(is_blank) * BLANK_INTERRUPT) | self.status_interrupt()
    }

    /// The line goes up once, however many reasons hold it up.
    pub fn status_interrupt(&mut self) -> u8 {
        let has_status = self.is_on() && self.has_status();
        let is_new = has_status && !self.had_status;
        self.had_status = has_status;
        u8::from(is_new) * STATUS_INTERRUPT
    }

    fn change_mode(&mut self) -> bool {
        match self.mode {
            Mode::FindingSprites => (self.mode, self.change_at) = (Mode::Drawing, DRAWING_TO),
            Mode::Drawing => {
                self.draw_line();
                (self.mode, self.change_at) = (Mode::LineEnd, DOTS);
            }
            Mode::Blank if self.change_at == LAST_LINE_IS_0_FROM => self.change_at = DOTS,
            Mode::LineEnd | Mode::Blank => {
                self.dot = 0;
                self.line = if self.line == LAST_LINE { 0 } else { self.line + 1 };
                if usize::from(self.line) >= HEIGHT {
                    let is_last = self.line == LAST_LINE;
                    (self.mode, self.change_at) = (Mode::Blank, if is_last { LAST_LINE_IS_0_FROM } else { DOTS });
                    let is_first = usize::from(self.line) == HEIGHT;
                    self.frames += u64::from(is_first);
                    return is_first;
                }
                if self.line == 0 {
                    (self.has_window_begun, self.window_line) = (false, 0);
                }
                (self.mode, self.change_at) = (Mode::FindingSprites, DRAWING_FROM);
            }
        }
        false
    }

    fn pattern(&self, tile: u8, row: u8) -> [u8; 2] {
        let base = if self.control & FIRST_TILES != 0 || tile >= 0x80 { 0 } else { 0x1000 };
        self.pattern_at(base + usize::from(tile) * 16 + usize::from(row) * 2)
    }

    fn pattern_at(&self, place: usize) -> [u8; 2] {
        [self.memory[place], self.memory[place + 1]]
    }

    fn draw_map(&self, numbers: &mut [u8], has_second_map: bool, x: u8, y: u8) {
        let map = if has_second_map { 0x1C00 } else { 0x1800 } + usize::from(y / 8) * 32;
        let mut line = [0; WIDTH + 8];
        for (column, tile) in line.as_chunks_mut().0.iter_mut().enumerate() {
            let number = self.memory[map + (usize::from(x / 8) + column) % 32];
            *tile = numbers_of(self.pattern(number, y % 8));
        }
        numbers.copy_from_slice(&line[usize::from(x % 8)..][..numbers.len()]);
    }

    fn draw_line(&mut self) {
        let mut numbers = [0; WIDTH];
        if self.control & HAS_BACKGROUND != 0 {
            let [y, x] = self.scroll;
            self.draw_map(&mut numbers, self.control & BACKGROUND_MAP != 0, x, y.wrapping_add(self.line));
            self.draw_window(&mut numbers);
        }
        let shades =
            |colors: u8| core::array::from_fn::<_, 4, _>(|number| COLORS[usize::from(colors >> (2 * number) & 3)]);
        let shown = shades(self.colors[0]);
        let mut pixels = numbers.map(|number| shown[usize::from(number & 3)]);
        if self.control & HAS_SPRITES != 0 {
            let shown = [shades(self.colors[1]), shades(self.colors[2])];
            self.draw_sprites(&numbers, &mut pixels, &shown);
        }
        self.pixels.as_chunks_mut::<WIDTH>().0[usize::from(self.line)] = pixels;
    }

    fn draw_window(&mut self, numbers: &mut [u8; WIDTH]) {
        let [y, x] = self.window;
        self.has_window_begun |= y == self.line;
        if !self.has_window_begun || self.control & HAS_WINDOW == 0 || usize::from(x) >= WIDTH + 7 {
            return;
        }
        let (left, skipped) = (usize::from(x.saturating_sub(7)), 7_u8.saturating_sub(x));
        self.draw_map(&mut numbers[left..], self.control & WINDOW_MAP != 0, skipped, self.window_line);
        self.window_line += 1;
    }

    /// Of two sprites the one further left is in front, and of two at the same place the first in memory.
    fn draw_sprites(&self, background: &[u8; WIDTH], pixels: &mut [u32; WIDTH], shown: &[[u32; 4]; 2]) {
        let height = if self.control & TALL_SPRITES != 0 { 16 } else { 8 };
        let line = self.line + 16;
        let is_on_line = |sprite: &&[u8; 4]| (sprite[0]..sprite[0].saturating_add(height)).contains(&line);
        let mut on_line = [[0; 4]; SPRITES_ON_A_LINE];
        let mut count = 0;
        for (place, sprite) in on_line.iter_mut().zip(self.sprites.as_chunks().0.iter().filter(is_on_line)) {
            *place = *sprite;
            count += 1;
        }
        let on_line = &mut on_line[..count];
        on_line.sort_by_key(|sprite| sprite[1]);
        for &[y, x, tile, flags] in on_line.iter().rev() {
            let row = if flags & FLIPPED_DOWN != 0 { height - 1 - (line - y) } else { line - y };
            let tile = if height == 16 { tile & 0xFE } else { tile };
            let pattern = self.pattern_at(usize::from(tile) * 16 + usize::from(row) * 2);
            let shown = &shown[usize::from(flags & SECOND_COLORS != 0)];
            let mut numbers = numbers_of(pattern);
            if flags & FLIPPED_ACROSS != 0 {
                numbers.reverse();
            }
            for (at, number) in (usize::from(x)..).zip(numbers).filter(|(_, number)| *number != 0) {
                let Some(at) = at.checked_sub(8).filter(|&at| at < WIDTH) else { continue };
                if flags & BEHIND == 0 || background[at] == 0 {
                    pixels[at] = shown[usize::from(number & 3)];
                }
            }
        }
    }
}

/// One byte for each bit, the highest bit first.
const SPREAD: [u64; 256] = {
    let mut table = [0; 256];
    let mut byte = 0;
    while byte < 256 {
        let mut bit = 0;
        while bit < 8 {
            table[byte] |= (byte as u64 >> (7 - bit) & 1) << (8 * bit);
            bit += 1;
        }
        byte += 1;
    }
    table
};

fn numbers_of([low, high]: [u8; 2]) -> [u8; 8] {
    (SPREAD[usize::from(low)] | SPREAD[usize::from(high)] << 1).to_le_bytes()
}
