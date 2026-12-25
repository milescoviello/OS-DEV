/// Xorshift. A state of zero would stay zero.
pub struct Random(u32);

impl Random {
    pub const USUAL_START: u32 = 2_463_534_242;

    pub const fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub fn from_uptime() -> Self {
        let seed = crate::uptime_ms() as u32 ^ 0x9E37_79B9;
        let mut random = Self(if seed == 0 { 0xC0_FFEE } else { seed });
        (0..8).for_each(|_| _ = random.number());
        random
    }

    pub fn from_time(start: u32) -> Self {
        let mut room = [0; 24];
        let text = crate::time::text(&mut room);
        let seed = text.iter().fold(start, |seed, &byte| seed.wrapping_mul(31).wrapping_add(byte.into()));
        Self(if seed == 0 { 12345 } else { seed })
    }

    pub fn number(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    pub fn below(&mut self, limit: u32) -> u32 {
        self.number() % limit
    }
}
