const MOST_FIELDS: usize = 32;
const MOST_USAGES: usize = 16;
const MOST_REPORTS: usize = 16;
const MOST_NESTED: usize = 4;
const MOST_KEYS: usize = 6;
const MOST_MEDIA_KEYS: usize = 4;

const DESKTOP: u16 = 0x01;
const KEYS: u16 = 0x07;
const BUTTONS: u16 = 0x09;
const MEDIA: u16 = 0x0C;
const TOUCH: u16 = 0x0D;

const X: u16 = 0x30;
const Y: u16 = 0x31;
const WHEEL: u16 = 0x38;
const TOUCHES: u16 = 0x42;
const FIRST_MODIFIER: u16 = 0xE0;
const LAST_MODIFIER: u16 = 0xE7;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Usage {
    page: u16,
    id: u16,
}

#[derive(Clone, Copy, Debug, Default)]
struct Field {
    report: u8,
    at: usize,
    size: usize,
    count: usize,
    first: Usage,
    lists_keys: bool,
    is_relative: bool,
    least: i32,
    most: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    fields: [Field; MOST_FIELDS],
    count: usize,
    has_numbers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    By(i32),
    At { place: i32, most: i32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub modifiers: u8,
    pub pressed: [u8; MOST_KEYS],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub keys: Option<Keys>,
    pub buttons: Option<u8>,
    pub x: Option<Place>,
    pub y: Option<Place>,
    pub wheel: i32,
    pub media: Option<[u16; MOST_MEDIA_KEYS]>,
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u16,
    least: i32,
    most: i32,
    size: usize,
    count: usize,
    report: u8,
}

#[derive(Clone, Copy, Default)]
struct Locals {
    usages: [Usage; MOST_USAGES],
    count: usize,
    first: Option<Usage>,
}

struct Item {
    kind: u8,
    value: u32,
    len: usize,
}

impl Item {
    fn signed(&self) -> i32 {
        match self.len {
            1 => i32::from(self.value as i8),
            2 => i32::from(self.value as i16),
            _ => self.value.cast_signed(),
        }
    }

    /// A long one has its page with it.
    const fn usage(&self, page: u16) -> Usage {
        let [low, high] = [self.value as u16, (self.value >> 16) as u16];
        Usage { page: if self.len == 4 { high } else { page }, id: low }
    }
}

fn items(mut bytes: &[u8]) -> impl Iterator<Item = Item> {
    const LONG: u8 = 0xFE;
    core::iter::from_fn(move || {
        loop {
            let (&first, rest) = bytes.split_first()?;
            if first == LONG {
                bytes = rest.get(2 + usize::from(*rest.first()?)..)?;
                continue;
            }
            let len = [0, 1, 2, 4][usize::from(first & 3)];
            let mut value = [0; 4];
            value[..len].copy_from_slice(rest.get(..len)?);
            bytes = &rest[len..];
            return Some(Item { kind: first & !3, value: u32::from_le_bytes(value), len });
        }
    })
}

struct Reader {
    layout: Layout,
    globals: Globals,
    saved: [Globals; MOST_NESTED],
    saved_count: usize,
    locals: Locals,
    lengths: [(u8, usize); MOST_REPORTS],
}

impl Reader {
    fn add_usage(&mut self, usage: Usage) {
        if let Some(place) = self.locals.usages.get_mut(self.locals.count) {
            *place = usage;
            self.locals.count += 1;
        }
    }

    fn save(&mut self) {
        if let Some(place) = self.saved.get_mut(self.saved_count) {
            *place = self.globals;
            self.saved_count += 1;
        }
    }

    fn restore(&mut self) {
        if let Some(count) = self.saved_count.checked_sub(1) {
            (self.saved_count, self.globals) = (count, self.saved[count]);
        }
    }

    fn length_so_far(&mut self, more: usize) -> Option<usize> {
        let report = self.globals.report;
        let is_its = |&&mut (number, len): &&mut (u8, usize)| number == report || len == 0;
        let place = self.lengths.iter_mut().find(is_its)?;
        let before = place.1;
        *place = (report, before.checked_add(more)?);
        Some(before)
    }

    fn add_field(&mut self, field: Field) {
        if let Some(place) = self.layout.fields.get_mut(self.layout.count) {
            *place = field;
            self.layout.count += 1;
        }
    }

    fn add_input(&mut self, flags: u32) -> Option<()> {
        const IS_PADDING: u32 = 1 << 0;
        const HAS_ONE_FOR_EACH: u32 = 1 << 1;
        const IS_RELATIVE: u32 = 1 << 2;
        let Globals { least, most, size, count, report, .. } = self.globals;
        let start = self.length_so_far(size.checked_mul(count)?)?;
        if flags & IS_PADDING != 0 || size == 0 || size > 32 {
            return Some(());
        }
        let lists_keys = flags & HAS_ONE_FOR_EACH == 0;
        let whole = Field {
            report,
            at: start,
            size,
            count,
            first: self.locals.first.unwrap_or_default(),
            lists_keys,
            is_relative: flags & IS_RELATIVE != 0,
            least,
            most,
        };
        let usages = self.locals;
        if lists_keys || usages.count == 0 {
            self.add_field(Field { first: whole.first_or(usages.usages[0]), ..whole });
            return Some(());
        }
        for index in 0..count.min(MOST_FIELDS) {
            let first = usages.usages[index.min(usages.count - 1)];
            self.add_field(Field { at: start + index * size, count: 1, first, ..whole });
        }
        Some(())
    }

    fn take(&mut self, item: &Item) -> Option<()> {
        let globals = &mut self.globals;
        match item.kind {
            0x04 => globals.page = item.value as u16,
            0x14 => globals.least = item.signed(),
            // Many devices write a maximum of 255 in one byte, which would be -1.
            0x24 => globals.most = if globals.least < 0 { item.signed() } else { item.value.cast_signed() },
            0x74 => globals.size = item.value as usize,
            0x84 => {
                globals.report = item.value as u8;
                self.layout.has_numbers = true;
            }
            0x94 => globals.count = item.value as usize,
            0xA4 => self.save(),
            0xB4 => self.restore(),
            0x08 => {
                let usage = item.usage(globals.page);
                self.add_usage(usage);
            }
            0x18 => self.locals.first = Some(item.usage(globals.page)),
            0x80 => {
                self.add_input(item.value)?;
                self.locals = Locals::default();
            }
            0x90 | 0xA0 | 0xB0 | 0xC0 => self.locals = Locals::default(),
            _ => {}
        }
        Some(())
    }
}

impl Field {
    fn first_or(&self, other: Usage) -> Usage {
        if self.first == Usage::default() { other } else { self.first }
    }

    fn value(&self, report: &[u8], index: usize) -> Option<i32> {
        let at = self.at + index * self.size;
        let mut bits = 0u64;
        for (place, byte) in (at / 8..=(at + self.size - 1) / 8).enumerate() {
            bits |= u64::from(*report.get(byte)?) << (place * 8);
        }
        let unused = 64 - self.size;
        let bits = bits >> (at % 8) << unused;
        Some(if self.least < 0 { (bits.cast_signed() >> unused) as i32 } else { (bits >> unused) as i32 })
    }

    fn pressed(&self, report: &[u8]) -> impl Iterator<Item = u16> {
        (0..self.count).filter_map(move |index| {
            let value = self.value(report, index)?;
            if self.lists_keys {
                let is_key = value >= self.least && value <= self.most;
                is_key.then(|| self.first.id.wrapping_add((value - self.least) as u16))
            } else {
                (value != 0).then(|| self.first.id.wrapping_add(index as u16))
            }
        })
    }

    fn place(&self, report: &[u8]) -> Option<Place> {
        let value = self.value(report, 0)?;
        Some(if self.is_relative {
            Place::By(value)
        } else {
            Place::At { place: value.saturating_sub(self.least), most: self.most.saturating_sub(self.least).max(1) }
        })
    }
}

impl State {
    fn add(&mut self, field: &Field, report: &[u8]) {
        match (field.first.page, field.first.id) {
            (KEYS, _) => {
                let keys = self.keys.get_or_insert_default();
                for key in field.pressed(report) {
                    match key {
                        FIRST_MODIFIER..=LAST_MODIFIER => keys.modifiers |= 1 << (key - FIRST_MODIFIER),
                        1..FIRST_MODIFIER => put(&mut keys.pressed, key as u8),
                        _ => {}
                    }
                }
            }
            (BUTTONS, _) => {
                let buttons = self.buttons.get_or_insert_default();
                field.pressed(report).filter(|button| (1..=8).contains(button)).for_each(|button| {
                    *buttons |= 1 << (button - 1);
                });
            }
            (TOUCH, TOUCHES) => {
                let is_down = field.value(report, 0).is_some_and(|value| value != 0);
                *self.buttons.get_or_insert_default() |= u8::from(is_down);
            }
            (MEDIA, _) => {
                let media = self.media.get_or_insert_default();
                field.pressed(report).filter(|&key| key != 0).for_each(|key| put(media, key));
            }
            (DESKTOP, X) => self.x = field.place(report),
            (DESKTOP, Y) => self.y = field.place(report),
            (DESKTOP, WHEEL) => self.wheel += field.value(report, 0).unwrap_or(0),
            _ => {}
        }
    }
}

fn put<T: Default + PartialEq>(places: &mut [T], key: T) {
    if let Some(place) = places.iter_mut().find(|place| **place == T::default()) {
        *place = key;
    }
}

impl Layout {
    pub fn new(descriptor: &[u8]) -> Option<Self> {
        let layout = Self { fields: [Field::default(); MOST_FIELDS], count: 0, has_numbers: false };
        let mut reader = Reader {
            layout,
            globals: Globals::default(),
            saved: [Globals::default(); MOST_NESTED],
            saved_count: 0,
            locals: Locals::default(),
            lengths: [(0, 0); MOST_REPORTS],
        };
        for item in items(descriptor) {
            reader.take(&item)?;
        }
        (reader.layout.count != 0).then_some(reader.layout)
    }

    fn fields(&self) -> &[Field] {
        &self.fields[..self.count]
    }

    pub fn has_keys(&self) -> bool {
        self.fields().iter().any(|field| field.first.page == KEYS)
    }

    pub fn has_pointer(&self) -> bool {
        self.fields().iter().any(|field| field.first == Usage { page: DESKTOP, id: X })
    }

    pub fn read(&self, report: &[u8]) -> State {
        let mut state = State::default();
        let (number, values) = match report.split_first() {
            Some((&number, rest)) if self.has_numbers => (number, rest),
            _ => (0, report),
        };
        for field in self.fields().iter().filter(|field| field.report == number) {
            state.add(field, values);
        }
        state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYBOARD: &[u8] = &[
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01,
        0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01,
        0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65,
        0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00, 0xC0,
    ];

    const RECEIVER: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03,
        0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x05, 0x81, 0x01, 0x05, 0x01, 0x16, 0x01,
        0xF8, 0x26, 0xFF, 0x07, 0x75, 0x0C, 0x95, 0x02, 0x09, 0x30, 0x09, 0x31, 0x81, 0x06, 0x15, 0x81, 0x25, 0x7F,
        0x75, 0x08, 0x95, 0x01, 0x09, 0x38, 0x81, 0x06, 0xC0, 0xC0, 0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x03,
        0x75, 0x10, 0x95, 0x02, 0x15, 0x01, 0x26, 0x8C, 0x02, 0x19, 0x01, 0x2A, 0x8C, 0x02, 0x81, 0x00, 0xC0,
    ];

    const TABLET: &[u8] = &[
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00,
        0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30,
        0x09, 0x31, 0x15, 0x00, 0x26, 0xFF, 0x7F, 0x35, 0x00, 0x46, 0xFF, 0x7F, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02,
        0xC0, 0xC0,
    ];

    #[test]
    fn a_keyboard_says_which_keys_are_down() {
        let layout = Layout::new(KEYBOARD).unwrap();
        assert!(layout.has_keys() && !layout.has_pointer());
        let state = layout.read(&[0x22, 0, 4, 0x28, 0, 0, 0, 0]);
        let keys = Keys { modifiers: 0x22, pressed: [4, 0x28, 0, 0, 0, 0] };
        assert_eq!(state, State { keys: Some(keys), ..State::default() });
        assert_eq!(layout.read(&[0; 8]).keys, Some(Keys::default()));
    }

    #[test]
    fn one_device_has_reports_of_several_kinds() {
        let layout = Layout::new(RECEIVER).unwrap();
        assert!(layout.has_pointer() && !layout.has_keys());
        let state = layout.read(&[2, 0b101, 0xFE, 0x3F, 0x00, 0xFF]);
        let wanted = State {
            buttons: Some(0b101),
            x: Some(Place::By(-2)),
            y: Some(Place::By(3)),
            wheel: -1,
            ..State::default()
        };
        assert_eq!(state, wanted);
        assert_eq!(layout.read(&[3, 0xE9, 0, 0, 0]).media, Some([0xE9, 0, 0, 0]));
        assert_eq!(layout.read(&[3, 0, 0, 0, 0]).media, Some([0; 4]));
        assert_eq!(layout.read(&[9, 1, 2, 3]), State::default());
    }

    #[test]
    fn a_tablet_says_where_it_is() {
        let state = Layout::new(TABLET).unwrap().read(&[1, 0xFF, 0x7F, 0, 0x40]);
        assert_eq!(state.x, Some(Place::At { place: 0x7FFF, most: 0x7FFF }));
        assert_eq!(state.y, Some(Place::At { place: 0x4000, most: 0x7FFF }));
        assert_eq!(state.buttons, Some(1));
    }

    #[test]
    fn a_short_report_leaves_out_what_it_does_not_have() {
        let layout = Layout::new(RECEIVER).unwrap();
        assert_eq!(layout.read(&[2, 1]), State { buttons: Some(1), ..State::default() });
        assert_eq!(layout.read(&[]), State::default());
    }

    #[test]
    fn damaged_descriptors_are_read_to_their_end() {
        for descriptor in [KEYBOARD, RECEIVER, TABLET] {
            for at in 0..descriptor.len() {
                for damage in [0, 1, 0x7F, 0x80, 0xFE, 0xFF] {
                    let mut bytes = [0; 128];
                    bytes[..descriptor.len()].copy_from_slice(descriptor);
                    bytes[at] = damage;
                    for part in [&bytes[..descriptor.len()], &bytes[..at]] {
                        let Some(layout) = Layout::new(part) else { continue };
                        layout.read(&[2; 9]);
                        layout.read(&[0xFF; 64]);
                    }
                }
            }
        }
    }
}
