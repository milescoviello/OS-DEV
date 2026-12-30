use crate::signals::{INTERRUPT, QUIT, STOP_FROM_TERMINAL, Signal};

const MOST_KEYS: usize = 19;
const FIRST_KEY: usize = 17;
pub const SIZE: usize = FIRST_KEY + MOST_KEYS;

const IGNORES_RETURN: u32 = 0x80;
const RETURN_ENDS_LINE: u32 = 0x100;
const LINE_IS_RETURN: u32 = 0x40;
const KEYS_HOLD_OUTPUT: u32 = 0x400;
const IS_UTF_8: u32 = 0x4000;

const CHANGES_OUTPUT: u32 = 0x1;
const RETURNS_AT_LINE_END: u32 = 0x4;

const RAISES_SIGNALS: u32 = 0x1;
const EDITS_LINES: u32 = 0x2;
const ECHOES: u32 = 0x8;
const KEEPS_TYPED_AT_SIGNAL: u32 = 0x80;
const STOPS_WRITERS_BEHIND: u32 = 0x100;
const SHOWS_CONTROL_KEYS: u32 = 0x200;
const HAS_MORE_KEYS: u32 = 0x8000;
pub const MODES: u32 = RAISES_SIGNALS | EDITS_LINES | ECHOES;

const CODE_OF_SPEED: u32 = 0o10_017;
const OTHER_SPEED: u32 = 0o10_000;
const SPEEDS: [u32; 32] = [
    0, 50, 75, 110, 134, 150, 200, 300, 600, 1200, 1800, 2400, 4800, 9600, 19_200, 38_400, 0, 57_600, 115_200, 230_400,
    460_800, 500_000, 576_000, 921_600, 1_000_000, 1_152_000, 1_500_000, 2_000_000, 2_500_000, 3_000_000, 3_500_000,
    4_000_000,
];

const NO_KEY: u8 = 0;

#[derive(Clone, Copy)]
#[repr(usize)]
pub enum Key {
    Interrupt,
    Quit,
    Erase,
    EraseLine,
    EndOfFile,
    Time,
    Least,
    Start = 8,
    Stop,
    Suspend,
    EndOfLine,
    EraseWord = 14,
    TakeNext,
    OtherEndOfLine,
}

pub struct Patience {
    pub least: usize,
    pub most_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    input: u32,
    output: u32,
    control: u32,
    local: u32,
    keys: [u8; MOST_KEYS],
    other_speeds: [u32; 2],
}

impl Settings {
    pub const USUAL: Self = Self {
        input: 0x0500,
        output: 0x0005,
        control: 0x00BF,
        local: 0x8A3B,
        keys: [3, 28, 127, 21, 4, 0, 1, 0, 17, 19, 26, 0, 18, 15, 23, 22, 0, 0, 0],
        other_speeds: [0; 2],
    };

    pub const OF_OWN_PROGRAMS: Self = Self {
        input: 0,
        output: 0,
        local: MODES,
        keys: [3, 0, 127, 21, 4, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ..Self::USUAL
    };

    pub fn from_bytes(bytes: &[u8; SIZE]) -> Self {
        let mut words = [0; 4];
        words.iter_mut().zip(bytes.as_chunks().0).for_each(|(word, bytes)| *word = u32::from_le_bytes(*bytes));
        let [input, output, control, local] = words;
        let mut keys = [0; MOST_KEYS];
        keys.copy_from_slice(&bytes[FIRST_KEY..]);
        Self { input, output, control, local, keys, other_speeds: [0; 2] }
    }

    pub fn with_speeds(self, other_speeds: [u32; 2]) -> Self {
        Self { other_speeds, ..self }
    }

    /// Of the input and of the output. The flags have a code for the usual ones, and the input's code is zero when it is
    /// as fast as the output.
    pub fn speeds(&self) -> [u32; 2] {
        const INPUT_SHIFT: u32 = 16;
        let speed = |code: u32, other: u32| match code & CODE_OF_SPEED {
            OTHER_SPEED => other,
            code => SPEEDS.get((code & 0xF | (code & OTHER_SPEED) >> 8) as usize).copied().unwrap_or(0),
        };
        let [input, output] = self.other_speeds;
        let output = speed(self.control, output);
        let code_of_input = self.control >> INPUT_SHIFT;
        [if code_of_input & CODE_OF_SPEED == 0 { output } else { speed(code_of_input, input) }, output]
    }

    pub fn bytes(&self) -> [u8; SIZE] {
        let mut bytes = [0; SIZE];
        let words = [self.input, self.output, self.control, self.local];
        bytes.as_chunks_mut().0.iter_mut().zip(words).for_each(|(bytes, word)| *bytes = word.to_le_bytes());
        bytes[FIRST_KEY..].copy_from_slice(&self.keys);
        bytes
    }

    pub fn modes(&self) -> u32 {
        self.local & MODES
    }

    pub fn set_modes(&mut self, modes: u32) {
        self.local = self.local & !MODES | modes & MODES;
    }

    pub fn key(&self, key: Key) -> u8 {
        self.keys[key as usize]
    }

    pub fn is_key(&self, byte: u8, key: Key) -> bool {
        byte != NO_KEY && byte == self.key(key)
    }

    pub fn is_extra_key(&self, byte: u8, key: Key) -> bool {
        self.local & HAS_MORE_KEYS != 0 && self.is_key(byte, key)
    }

    pub fn wants_return(&self) -> bool {
        self.input & RETURN_ENDS_LINE == 0
    }

    pub fn wants_signals(&self) -> bool {
        self.local & RAISES_SIGNALS != 0
    }

    pub fn reads_lines(&self) -> bool {
        self.local & EDITS_LINES != 0
    }

    pub fn shows_typed(&self) -> bool {
        self.local & ECHOES != 0
    }

    pub fn shows_control_keys(&self) -> bool {
        self.local & SHOWS_CONTROL_KEYS != 0
    }

    pub fn keeps_typed_at_signal(&self) -> bool {
        self.local & KEEPS_TYPED_AT_SIGNAL != 0
    }

    pub fn stops_writers_behind(&self) -> bool {
        self.local & STOPS_WRITERS_BEHIND != 0
    }

    pub fn keys_hold_output(&self) -> bool {
        self.input & KEYS_HOLD_OUTPUT != 0
    }

    pub fn is_utf_8(&self) -> bool {
        self.input & IS_UTF_8 != 0
    }

    pub fn returns_at_line_end(&self) -> bool {
        const BOTH: u32 = CHANGES_OUTPUT | RETURNS_AT_LINE_END;
        self.output & BOTH == BOTH
    }

    pub fn typed(&self, byte: u8) -> Option<u8> {
        match byte {
            b'\r' if self.input & IGNORES_RETURN != 0 => None,
            b'\r' if self.input & RETURN_ENDS_LINE != 0 => Some(b'\n'),
            b'\n' if self.input & LINE_IS_RETURN != 0 => Some(b'\r'),
            _ => Some(byte),
        }
    }

    pub fn signal_of(&self, byte: u8) -> Option<Signal> {
        let signals = [(Key::Interrupt, INTERRUPT), (Key::Quit, QUIT), (Key::Suspend, STOP_FROM_TERMINAL)];
        let found = signals.into_iter().find(|(key, _)| self.is_key(byte, *key));
        found.filter(|_| self.wants_signals()).map(|(_, signal)| signal)
    }

    pub fn patience(&self) -> Patience {
        const MS_PER_STEP: u64 = 100;
        if self.reads_lines() {
            return Patience { least: 1, most_ms: 0 };
        }
        Patience { least: self.key(Key::Least).into(), most_ms: u64::from(self.key(Key::Time)) * MS_PER_STEP }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_the_same_after_a_way_through_bytes() {
        let bytes = Settings::USUAL.bytes();
        assert_eq!(Settings::from_bytes(&bytes), Settings::USUAL);
        assert_eq!((bytes[0], bytes[1], bytes[FIRST_KEY + 10]), (0, 5, 26));
    }

    #[test]
    fn return_ends_a_line_unless_the_program_wants_it() {
        assert_eq!(Settings::USUAL.typed(b'\r'), Some(b'\n'));
        assert_eq!(Settings { input: 0, ..Settings::USUAL }.typed(b'\r'), Some(b'\r'));
        assert_eq!(Settings { input: IGNORES_RETURN, ..Settings::USUAL }.typed(b'\r'), None);
        assert_eq!(Settings { input: LINE_IS_RETURN, ..Settings::USUAL }.typed(b'\n'), Some(b'\r'));
    }
}
