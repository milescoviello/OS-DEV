use crate::registers::Registers;

const INTERRUPTS_OFF: u32 = 0x014;
const INTERFACES: u32 = 0x048;
const IDENTITY: u32 = 0x084;
const CONTROL: u32 = 0x100;
const STATE: u32 = 0x10C;
const CONTROL_ALIAS: u32 = 0x130;
const CODE_PLACE: u32 = 0x180;
const CODE: u32 = 0x184;
const CODE_TAG: u32 = 0x188;
const DATA_PLACE: u32 = 0x1C0;
const DATA: u32 = 0x1C4;
const RESET: u32 = 0x3C0;

const MOVES_ON_WRITE: u32 = 1 << 24;
const IS_SECURE: u32 = 1 << 28;
const IS_SCRUBBING: u32 = 6;
const STARTS: u32 = 2;
const USES_ALIAS: u32 = 1 << 6;
const BLOCK_WORDS: usize = 64;
const SCRUB_MS: u32 = 10;

#[derive(Clone, Copy)]
pub struct Falcon(pub u32);

impl Falcon {
    pub fn read(self, registers: &mut Registers, register: u32) -> u32 {
        registers.read(self.0 + register)
    }

    pub fn write(self, registers: &mut Registers, register: u32, value: u32) {
        registers.write(self.0 + register, value);
    }

    pub fn change(self, registers: &mut Registers, register: u32, cleared: u32, set: u32) {
        registers.change(self.0 + register, cleared, set);
    }

    pub fn is_scrubbed(self, registers: &mut Registers) -> bool {
        registers.wait_for(self.0 + STATE, IS_SCRUBBING, 0, SCRUB_MS)
    }

    pub fn reset(self, registers: &mut Registers) -> bool {
        self.change(registers, RESET, 1, 1);
        registers.card.wait(core::time::Duration::from_millis(1));
        self.change(registers, RESET, 1, 0);
        self.is_scrubbed(registers)
    }

    pub fn silence(self, registers: &mut Registers) {
        self.change(registers, INTERFACES, 3, 0);
        self.write(registers, INTERRUPTS_OFF, u32::MAX);
    }

    pub fn tell_identity(self, registers: &mut Registers) {
        let identity = registers.read(crate::IDENTITY);
        self.write(registers, IDENTITY, identity);
    }

    pub fn load_code(self, registers: &mut Registers, to: u32, words: &[u32], first_tag: u32, is_secure: bool) {
        let security = if is_secure { IS_SECURE } else { 0 };
        self.write(registers, CODE_PLACE, MOVES_ON_WRITE | security | to);
        for (tag, block) in (first_tag..).zip(words.chunks(BLOCK_WORDS)) {
            self.write(registers, CODE_TAG, tag);
            let padding = core::iter::repeat(&0);
            block.iter().chain(padding).take(BLOCK_WORDS).for_each(|&word| self.write(registers, CODE, word));
        }
    }

    pub fn load_data(self, registers: &mut Registers, to: u32, words: impl IntoIterator<Item = u32>) {
        self.write(registers, DATA_PLACE, MOVES_ON_WRITE | to);
        words.into_iter().for_each(|word| self.write(registers, DATA, word));
    }

    pub fn read_data(self, registers: &mut Registers, at: u32) -> u32 {
        self.write(registers, DATA_PLACE, at);
        self.read(registers, DATA)
    }

    pub fn start(self, registers: &mut Registers) {
        let uses_alias = self.read(registers, CONTROL) & USES_ALIAS != 0;
        self.write(registers, if uses_alias { CONTROL_ALIAS } else { CONTROL }, STARTS);
    }
}
