pub type Id = u32;
pub const NO_OBJECT: Id = 0;

pub const HEADER: usize = 8;

pub struct Arguments<'a>(pub &'a [u8]);

pub trait Read<'a>: Sized {
    fn read(arguments: &mut Arguments<'a>) -> Option<Self>;
}

impl Read<'_> for u32 {
    fn read(arguments: &mut Arguments) -> Option<Self> {
        let (word, rest) = arguments.0.split_first_chunk()?;
        arguments.0 = rest;
        Some(Self::from_le_bytes(*word))
    }
}

impl Read<'_> for i32 {
    fn read(arguments: &mut Arguments) -> Option<Self> {
        u32::read(arguments).map(u32::cast_signed)
    }
}

impl Read<'_> for () {
    fn read(arguments: &mut Arguments) -> Option<Self> {
        u32::read(arguments).map(|_| ())
    }
}

impl Read<'_> for Option<Id> {
    fn read(arguments: &mut Arguments) -> Option<Self> {
        Some(u32::read(arguments).filter(|&id| id != 0))
    }
}

impl<'a> Read<'a> for &'a [u8] {
    fn read(arguments: &mut Arguments<'a>) -> Option<Self> {
        let len = u32::read(arguments)? as usize;
        let (padded, rest) = arguments.0.split_at_checked(len.checked_next_multiple_of(4)?)?;
        arguments.0 = rest;
        Some(&padded[..len])
    }
}

pub struct Event {
    bytes: [u8; Self::LONGEST],
    len: usize,
}

pub struct Fixed(pub i32);
pub struct Token(pub u32);

pub trait Write {
    fn write(self, event: &mut Event);
}

impl Event {
    const LONGEST: usize = 128;

    pub fn new(object: Id, opcode: u16) -> Self {
        let mut event = Self { bytes: [0; Self::LONGEST], len: 0 };
        object.write(&mut event);
        u32::from(opcode).write(&mut event);
        event
    }

    pub fn with(mut self, argument: impl Write) -> Self {
        argument.write(&mut self);
        let [low, high] = (self.len as u16).to_le_bytes();
        (self.bytes[6], self.bytes[7]) = (low, high);
        self
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn add(&mut self, bytes: &[u8]) {
        self.bytes[self.len..][..bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
    }
}

impl Write for () {
    fn write(self, _: &mut Event) {}
}

impl Write for u32 {
    fn write(self, event: &mut Event) {
        event.add(&self.to_le_bytes());
    }
}

impl Write for i32 {
    fn write(self, event: &mut Event) {
        self.cast_unsigned().write(event);
    }
}

impl<T: Write> Write for [T; 2] {
    fn write(self, event: &mut Event) {
        self.into_iter().for_each(|item| item.write(event));
    }
}

impl Write for Fixed {
    fn write(self, event: &mut Event) {
        self.0.wrapping_mul(256).write(event);
    }
}

impl Write for &str {
    fn write(self, event: &mut Event) {
        (self.len() as u32 + 1).write(event);
        event.add(self.as_bytes());
        event.len = (event.len + 1).next_multiple_of(4);
    }
}

impl Write for Token {
    fn write(self, event: &mut Event) {
        const PREFIX: &[u8] = b"osdev-";
        let mut text = [b'0'; 16];
        text[..PREFIX.len()].copy_from_slice(PREFIX);
        let digits = self.0.checked_ilog10().unwrap_or(0) as usize + 1;
        let mut rest = self.0;
        for place in text[PREFIX.len()..][..digits].iter_mut().rev() {
            *place += (rest % 10) as u8;
            rest /= 10;
        }
        core::str::from_utf8(&text[..PREFIX.len() + digits]).unwrap_or_default().write(event);
    }
}

impl Write for &[u32] {
    fn write(self, event: &mut Event) {
        (size_of_val(self) as u32).write(event);
        self.iter().for_each(|word| word.write(event));
    }
}
