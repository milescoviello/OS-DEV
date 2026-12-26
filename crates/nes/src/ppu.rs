use alloc::vec::Vec;

use crate::cartridge::Cartridge;
use crate::{HEIGHT, WIDTH};

const DOTS: u16 = 341;
const FIRST_BLANK_LINE: u16 = 241;
const LAST_LINE: u16 = 261;
const SPRITES_ON_A_LINE: usize = 8;

const NMI_AT_BLANK: u8 = 0x80;
const TALL_SPRITES: u8 = 0x20;
const BACKGROUND_TABLE: u8 = 0x10;
const SPRITE_TABLE: u8 = 0x08;
const DOWNWARDS: u8 = 0x04;

const GREY: u8 = 0x01;
const BACKGROUND_AT_LEFT: u8 = 0x02;
const SPRITES_AT_LEFT: u8 = 0x04;
const SHOWS_BACKGROUND: u8 = 0x08;
const SHOWS_SPRITES: u8 = 0x10;

const IS_BLANK: u8 = 0x80;
const SPRITE_0_HIT: u8 = 0x40;
const TOO_MANY_SPRITES: u8 = 0x20;

const BEHIND: u8 = 0x20;
const FLIPPED_ACROSS: u8 = 0x40;
const FLIPPED_DOWN: u8 = 0x80;

const COLORS: [u32; 64] = [
    0x666666, 0x002A88, 0x1412A7, 0x3B00A4, 0x5C007E, 0x6E0040, 0x6C0600, 0x561D00, 0x333500, 0x0B4800, 0x005200,
    0x004F08, 0x00404D, 0x000000, 0x000000, 0x000000, 0xADADAD, 0x155FD9, 0x4240FF, 0x7527FE, 0xA01ACC, 0xB71E7B,
    0xB53120, 0x994E00, 0x6B6D00, 0x388700, 0x0C9300, 0x008F32, 0x007C8D, 0x000000, 0x000000, 0x000000, 0xFFFEFF,
    0x64B0FF, 0x9290FF, 0xC676FF, 0xF36AFF, 0xFE6ECC, 0xFE8170, 0xEA9E22, 0xBCBE00, 0x88D800, 0x5CE430, 0x45E082,
    0x48CDDE, 0x4F4F4F, 0x000000, 0x000000, 0xFFFEFF, 0xC0DFFF, 0xD3D2FF, 0xE8C8FF, 0xFBC2FF, 0xFEC4EA, 0xFECCC5,
    0xF7D8A5, 0xE4E594, 0xCFEF96, 0xBDF4AB, 0xB3F3CC, 0xB5EBF2, 0xB8B8B8, 0x000000, 0x000000,
];

#[derive(Clone, Copy, Default)]
struct Sprite {
    x: u8,
    attributes: u8,
    patterns: [u8; 2],
}

const IS_FIRST_SPRITE: u8 = 0x80;

pub struct Ppu {
    control: u8,
    mask: u8,
    status: u8,
    sprite_at: u8,
    sprites: [u8; 256],
    palette: [u8; 32],
    colors: [u32; 32],
    names: [u8; 0x800],
    /// The scroll position and the address share these registers: 5 bits of column, 5 of row, 2 of table, 3 of line.
    address: u16,
    next_address: u16,
    fine_x: u8,
    has_first_half: bool,
    kept: u8,
    last_written: u8,
    line: u16,
    dot: u16,
    is_odd: bool,
    skips_blank: bool,
    tile: u8,
    attributes: u8,
    patterns: [u8; 2],
    background: [u16; 2],
    background_colors: [u16; 2],
    on_line: [Sprite; SPRITES_ON_A_LINE],
    count_on_line: usize,
    has_first_sprite: bool,
    sprite_line: [u8; WIDTH],
    pub frames: u64,
    pub pixels: Vec<u32>,
}

impl Ppu {
    pub fn new() -> Self {
        Self {
            control: 0,
            mask: 0,
            status: 0,
            sprite_at: 0,
            sprites: [0xFF; 256],
            palette: [0x0F; 32],
            colors: [0; 32],
            names: [0; 0x800],
            address: 0,
            next_address: 0,
            fine_x: 0,
            has_first_half: false,
            kept: 0,
            last_written: 0,
            line: LAST_LINE,
            dot: 0,
            is_odd: false,
            skips_blank: false,
            tile: 0,
            attributes: 0,
            patterns: [0; 2],
            background: [0; 2],
            background_colors: [0; 2],
            on_line: [Sprite::default(); SPRITES_ON_A_LINE],
            count_on_line: 0,
            has_first_sprite: false,
            sprite_line: [0; WIDTH],
            frames: 0,
            pixels: alloc::vec![0; WIDTH * HEIGHT],
        }
    }

    pub fn restart(&mut self) {
        (self.control, self.mask, self.has_first_half, self.kept) = (0, 0, false, 0);
    }

    pub fn wants_nmi(&self) -> bool {
        self.control & NMI_AT_BLANK != 0 && self.status & IS_BLANK != 0
    }

    fn is_drawing(&self) -> bool {
        self.mask & (SHOWS_BACKGROUND | SHOWS_SPRITES) != 0 && (self.line < HEIGHT as u16 || self.line == LAST_LINE)
    }

    pub fn read(&mut self, register: u16, cartridge: &mut Cartridge) -> u8 {
        let value = match register & 7 {
            2 => {
                let value = self.status | self.last_written & 0x1F;
                self.status &= !IS_BLANK;
                self.skips_blank = (self.line, self.dot) == (FIRST_BLANK_LINE, 1);
                self.has_first_half = false;
                value
            }
            4 => self.sprites[usize::from(self.sprite_at)],
            7 => self.read_data(cartridge),
            _ => self.last_written,
        };
        self.last_written = value;
        value
    }

    fn read_data(&mut self, cartridge: &mut Cartridge) -> u8 {
        let address = self.address & 0x3FFF;
        let value = if address >= 0x3F00 {
            self.kept = self.memory(address - 0x1000, cartridge);
            self.color_number(address) | self.last_written & 0xC0
        } else {
            let next = self.memory(address, cartridge);
            core::mem::replace(&mut self.kept, next)
        };
        self.move_on();
        cartridge.see_address(self.address);
        value
    }

    pub fn write(&mut self, register: u16, value: u8, cartridge: &mut Cartridge) {
        self.last_written = value;
        match register & 7 {
            0 => {
                self.control = value;
                self.next_address = self.next_address & !0x0C00 | u16::from(value & 3) << 10;
            }
            1 => {
                self.mask = value;
                self.mix_colors();
            }
            3 => self.sprite_at = value,
            4 => self.write_sprite(value),
            5 if !self.has_first_half => {
                self.fine_x = value & 7;
                self.next_address = self.next_address & !0x1F | u16::from(value >> 3);
                self.has_first_half = true;
            }
            5 => {
                let (fine, coarse) = (u16::from(value & 7) << 12, u16::from(value >> 3) << 5);
                self.next_address = self.next_address & !0x73E0 | fine | coarse;
                self.has_first_half = false;
            }
            6 if !self.has_first_half => {
                self.next_address = self.next_address & 0xFF | u16::from(value & 0x3F) << 8;
                self.has_first_half = true;
            }
            6 => {
                self.next_address = self.next_address & 0xFF00 | u16::from(value);
                self.address = self.next_address;
                self.has_first_half = false;
                cartridge.see_address(self.address);
            }
            7 => {
                self.store(self.address & 0x3FFF, value, cartridge);
                self.move_on();
                cartridge.see_address(self.address);
            }
            _ => {}
        }
    }

    pub fn write_sprite(&mut self, value: u8) {
        self.sprites[usize::from(self.sprite_at)] = value;
        self.sprite_at = self.sprite_at.wrapping_add(1);
    }

    fn move_on(&mut self) {
        if self.is_drawing() {
            self.move_right();
            self.move_down();
        } else {
            self.address = self.address.wrapping_add(if self.control & DOWNWARDS != 0 { 32 } else { 1 }) & 0x7FFF;
        }
    }

    fn memory(&mut self, address: u16, cartridge: &mut Cartridge) -> u8 {
        cartridge.see_address(address);
        match address {
            0..0x2000 => cartridge.read_picture(address),
            _ => match cartridge.name_place(address) {
                Ok(place) => self.names[place],
                Err(value) => value,
            },
        }
    }

    fn store(&mut self, address: u16, value: u8, cartridge: &mut Cartridge) {
        cartridge.see_address(address);
        match address {
            0..0x2000 => cartridge.write_picture(address, value),
            0x3F00.. => {
                self.palette[palette_place(address)] = value & 0x3F;
                self.mix_colors();
            }
            _ => match cartridge.name_place(address) {
                Ok(place) => self.names[place] = value,
                Err(_) => cartridge.write_name(address, value),
            },
        }
    }

    fn color_number(&self, address: u16) -> u8 {
        self.palette[palette_place(address)] & if self.mask & GREY != 0 { 0x30 } else { 0x3F }
    }

    fn mix_colors(&mut self) {
        for place in 0..32 {
            self.colors[usize::from(place)] = COLORS[usize::from(self.color_number(place))];
        }
    }

    fn move_right(&mut self) {
        if self.address & 0x1F == 0x1F {
            self.address = self.address & !0x1F ^ 0x0400;
        } else {
            self.address += 1;
        }
    }

    fn move_down(&mut self) {
        if self.address & 0x7000 != 0x7000 {
            self.address += 0x1000;
            return;
        }
        self.address &= !0x7000;
        let row = self.address >> 5 & 0x1F;
        let (row, table) = match row {
            29 => (0, 0x0800),
            31 => (0, 0),
            _ => (row + 1, 0),
        };
        self.address = (self.address & !0x03E0 | row << 5) ^ table;
    }

    /// The flag for the blank lines changes in dot 1 of two lines. An odd frame may be a dot shorter.
    pub fn dots_to_change(&self) -> u32 {
        let now = u32::from(self.line) * u32::from(DOTS) + u32::from(self.dot);
        let changes = [FIRST_BLANK_LINE, LAST_LINE, LAST_LINE + 1 + FIRST_BLANK_LINE];
        let next = changes.map(|line| u32::from(line) * u32::from(DOTS) + 2).into_iter().find(|&at| at > now);
        next.map_or(0, |next| (next - now).saturating_sub(1))
    }

    pub fn run(&mut self, dots: u32, cartridge: &mut Cartridge) {
        let mut left = dots;
        while left > 0 {
            left -= self.run_some(left, cartridge);
        }
    }

    fn run_some(&mut self, dots: u32, cartridge: &mut Cartridge) -> u32 {
        const TILE: u16 = 8;
        let is_visible = self.line < HEIGHT as u16;
        if self.dot > 1 && !self.is_drawing() && (!is_visible || self.dot > WIDTH as u16) {
            let step = dots.min(u32::from(DOTS - self.dot));
            self.advance(step as u16);
            return step;
        }
        if is_visible && self.is_drawing() && self.dot % TILE == 1 && self.dot < WIDTH as u16 && dots >= TILE.into() {
            self.draw_tile(cartridge);
            self.advance(TILE);
            return TILE.into();
        }
        self.tick(cartridge);
        1
    }

    fn advance(&mut self, dots: u16) {
        self.dot += dots;
        if self.dot < DOTS {
            return;
        }
        self.dot = 0;
        self.line += 1;
        if self.line > LAST_LINE {
            self.line = 0;
            self.is_odd = !self.is_odd;
        }
    }

    fn draw_tile(&mut self, cartridge: &mut Cartridge) {
        if self.dot > 1 {
            self.shift_background(1);
            self.load_background();
        }
        let left = self.dot - 1;
        for x in left..left + 8 {
            self.draw(x as u8, x - left);
        }
        self.shift_background(7);
        self.fetch_name(cartridge);
        self.fetch_attributes(cartridge);
        self.fetch_pattern(0, cartridge);
        self.fetch_pattern(1, cartridge);
        self.move_right();
        if self.dot + 7 == WIDTH as u16 {
            self.move_down();
        }
    }

    fn tick(&mut self, cartridge: &mut Cartridge) {
        if self.is_drawing() {
            self.fetch(cartridge);
        }
        if self.line < HEIGHT as u16 && (1..=WIDTH as u16).contains(&self.dot) {
            self.draw((self.dot - 1) as u8, 0);
        }
        match (self.line, self.dot) {
            (FIRST_BLANK_LINE, 1) => {
                if !core::mem::take(&mut self.skips_blank) {
                    self.status |= IS_BLANK;
                }
                self.frames += 1;
            }
            (LAST_LINE, 1) => self.status = 0,
            _ => {}
        }
        // Every other frame is one dot shorter while something is shown.
        let is_short = self.line == LAST_LINE && self.dot == DOTS - 3 && self.is_odd && self.is_drawing();
        self.advance(1 + u16::from(is_short));
    }

    fn shift_background(&mut self, dots: u8) {
        for register in self.background.iter_mut().chain(&mut self.background_colors) {
            *register <<= dots;
        }
    }

    fn fetch(&mut self, cartridge: &mut Cartridge) {
        if matches!(self.dot, 2..=257 | 322..=337) {
            self.shift_background(1);
        }
        match self.dot {
            1..=256 | 321..=336 => self.fetch_background(cartridge),
            257 => {
                self.load_background();
                self.address = self.address & !0x041F | self.next_address & 0x041F;
                self.choose_sprites();
            }
            258..=320 => self.fetch_sprite(cartridge),
            337 => {
                self.load_background();
                self.draw_sprites();
            }
            338 | 340 => _ = self.memory(0x2000 | self.address & 0x0FFF, cartridge),
            _ => {}
        }
        if self.dot == 256 {
            self.move_down();
        }
        if self.line == LAST_LINE && (280..=304).contains(&self.dot) {
            self.address = self.address & !0x7BE0 | self.next_address & 0x7BE0;
        }
    }

    fn fetch_background(&mut self, cartridge: &mut Cartridge) {
        match self.dot % 8 {
            1 => {
                self.load_background();
                self.fetch_name(cartridge);
            }
            3 => self.fetch_attributes(cartridge),
            5 => self.fetch_pattern(0, cartridge),
            7 => self.fetch_pattern(1, cartridge),
            0 => self.move_right(),
            _ => {}
        }
    }

    fn fetch_name(&mut self, cartridge: &mut Cartridge) {
        self.tile = self.memory(0x2000 | self.address & 0x0FFF, cartridge);
    }

    fn fetch_attributes(&mut self, cartridge: &mut Cartridge) {
        let place = 0x23C0 | self.address & 0x0C00 | self.address >> 4 & 0x38 | self.address >> 2 & 7;
        let shift = self.address >> 4 & 4 | self.address & 2;
        self.attributes = self.memory(place, cartridge) >> shift & 3;
    }

    fn fetch_pattern(&mut self, plane: u16, cartridge: &mut Cartridge) {
        let table = if self.control & BACKGROUND_TABLE != 0 { 0x1000 } else { 0 };
        let place = table | u16::from(self.tile) << 4 | plane << 3 | self.address >> 12;
        self.patterns[usize::from(plane)] = self.memory(place, cartridge);
    }

    fn load_background(&mut self) {
        if !matches!(self.dot, 9..=257 | 329..=337) {
            return;
        }
        for plane in 0..2 {
            self.background[plane] = self.background[plane] & 0xFF00 | u16::from(self.patterns[plane]);
            let color = if self.attributes >> plane & 1 != 0 { 0xFF } else { 0 };
            self.background_colors[plane] = self.background_colors[plane] & 0xFF00 | color;
        }
    }

    fn sprite_height(&self) -> u16 {
        if self.control & TALL_SPRITES != 0 { 16 } else { 8 }
    }

    fn choose_sprites(&mut self) {
        self.count_on_line = 0;
        self.has_first_sprite = false;
        self.sprite_at = 0;
        if self.line == LAST_LINE {
            return;
        }
        let height = self.sprite_height();
        for (index, &[y, _, attributes, x]) in self.sprites.as_chunks::<4>().0.iter().enumerate() {
            if !(u16::from(y)..u16::from(y) + height).contains(&self.line) {
                continue;
            }
            let Some(place) = self.on_line.get_mut(self.count_on_line) else {
                self.status |= TOO_MANY_SPRITES;
                break;
            };
            *place = Sprite { x, attributes, patterns: [index as u8, 0] };
            self.count_on_line += 1;
            self.has_first_sprite |= index == 0;
        }
    }

    fn fetch_sprite(&mut self, cartridge: &mut Cartridge) {
        let (slot, step) = (usize::from((self.dot - 257) / 8), (self.dot - 257) % 8);
        if !matches!(step, 4 | 6) {
            return;
        }
        let is_there = slot < self.count_on_line;
        let index = usize::from(self.on_line[slot].patterns[0]);
        // The number of the sprite waits in the first pattern until both are fetched.
        let [y, tile, attributes, _] = if is_there { self.sprites.as_chunks::<4>().0[index] } else { [0xFF; 4] };
        let height = self.sprite_height();
        let row = if is_there { self.line - u16::from(y) } else { 0 };
        let row = if attributes & FLIPPED_DOWN != 0 && is_there { height - 1 - row } else { row };
        let base = match (height, self.control & SPRITE_TABLE != 0) {
            (16, _) => u16::from(tile & 1) << 12 | u16::from(tile & 0xFE) << 4 | (row & 8) << 1,
            (_, is_second) => u16::from(is_second) << 12 | u16::from(tile) << 4,
        };
        let plane = usize::from(step == 6);
        let mut pattern = self.memory(base | row & 7 | (plane as u16) << 3, cartridge);
        if attributes & FLIPPED_ACROSS != 0 {
            pattern = pattern.reverse_bits();
        }
        if plane == 0 {
            self.patterns_of_sprite(slot)[1] = pattern;
        } else {
            let first = self.on_line[slot].patterns[1];
            *self.patterns_of_sprite(slot) = [first, pattern];
        }
    }

    fn patterns_of_sprite(&mut self, slot: usize) -> &mut [u8; 2] {
        &mut self.on_line[slot].patterns
    }

    /// The first sprite in memory is in front, so it is drawn last.
    fn draw_sprites(&mut self) {
        self.sprite_line.fill(0);
        for (slot, sprite) in self.on_line[..self.count_on_line].iter().enumerate().rev() {
            let first = if slot == 0 && self.has_first_sprite { IS_FIRST_SPRITE } else { 0 };
            let flags = first | sprite.attributes & BEHIND | 0x10 | (sprite.attributes & 3) << 2;
            for (column, place) in self.sprite_line[usize::from(sprite.x)..].iter_mut().take(8).enumerate() {
                let bit = |pattern: u8| pattern << column >> 7;
                let color = bit(sprite.patterns[1]) << 1 | bit(sprite.patterns[0]);
                if color != 0 {
                    *place = flags | color;
                }
            }
        }
    }

    fn background_at(&self, x: u8, shift: u16) -> u8 {
        if self.mask & SHOWS_BACKGROUND == 0 || x < 8 && self.mask & BACKGROUND_AT_LEFT == 0 {
            return 0;
        }
        let shift = 15 - u16::from(self.fine_x) - shift;
        let bit = |register: u16| (register >> shift) as u8 & 1;
        let [low, high] = self.background.map(bit);
        let [color_low, color_high] = self.background_colors.map(bit);
        if low | high == 0 { 0 } else { color_high << 3 | color_low << 2 | high << 1 | low }
    }

    fn sprite_at(&self, x: u8) -> u8 {
        let is_hidden = self.mask & SHOWS_SPRITES == 0 || x < 8 && self.mask & SPRITES_AT_LEFT == 0;
        if is_hidden { 0 } else { self.sprite_line[usize::from(x)] }
    }

    fn draw(&mut self, x: u8, shift: u16) {
        let is_off = self.mask & (SHOWS_BACKGROUND | SHOWS_SPRITES) == 0;
        let number = if is_off {
            if self.address & 0x3F00 == 0x3F00 { self.address as u8 & 0x1F } else { 0 }
        } else {
            let (background, sprite) = (self.background_at(x, shift), self.sprite_at(x));
            if sprite & IS_FIRST_SPRITE != 0 && background != 0 && x != 255 {
                self.status |= SPRITE_0_HIT;
            }
            let is_behind = sprite == 0 || sprite & BEHIND != 0 && background != 0;
            if is_behind { background } else { sprite & 0x1F }
        };
        self.pixels[usize::from(self.line) * WIDTH + usize::from(x)] = self.colors[usize::from(number)];
    }
}

/// The first colour of each sprite palette is the one of the background palette.
fn palette_place(address: u16) -> usize {
    let place = usize::from(address & 0x1F);
    if place & 0x13 == 0x10 { place & 0x0F } else { place }
}
