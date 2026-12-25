use super::use_display;
use crate::pci;
use crate::port::Port;

const VENDOR: u16 = 0x1234;
const DEVICE: u16 = 0x1111;
const INDEX_PORT: u16 = 0x1CE;
const DATA_PORT: u16 = 0x1CF;

const VERSION: u16 = 0;
const WIDTH: u16 = 1;
const HEIGHT: u16 = 2;
const BITS: u16 = 3;
const ENABLE: u16 = 4;
const ROW: u16 = 6;

const FIRST_VERSION: u16 = 0xB0C0;
const DISABLED: u16 = 0;
const ENABLED: u16 = 1;
const ALL_MEMORY_AT_ONCE: u16 = 0x40;

const LARGEST: [u16; 2] = [2560, 1440];

struct Registers {
    index: Port<u16>,
    data: Port<u16>,
}

impl Registers {
    fn new() -> Self {
        // SAFETY: these ports belong to the display, which only changes what it shows.
        unsafe { Self { index: Port::new(INDEX_PORT), data: Port::new(DATA_PORT) } }
    }

    fn read(&self, index: u16) -> u16 {
        self.index.write(index);
        self.data.read()
    }

    fn write(&self, index: u16, value: u16) {
        self.index.write(index);
        self.data.write(value);
    }
}

/// Everything is checked before the display changes, so that a refused mode leaves the old one as it is.
pub fn set_mode([width, height]: [u16; 2]) -> Option<()> {
    let bytes = u64::from(width) * u64::from(height) * 4;
    let is_possible = width > 0 && height > 0 && width <= LARGEST[0] && height <= LARGEST[1];
    let device = pci::find(VENDOR, DEVICE).filter(|_| is_possible)?;
    let registers = Registers::new();
    if registers.read(VERSION) < FIRST_VERSION {
        return None;
    }
    let address = device.memory(0)?;
    if device.memory_size(0).is_some_and(|size| size < bytes) {
        return None;
    }
    registers.write(ENABLE, DISABLED);
    registers.write(WIDTH, width);
    registers.write(HEIGHT, height);
    registers.write(BITS, 32);
    registers.write(ROW, width);
    registers.write(ENABLE, ENABLED | ALL_MEMORY_AT_ONCE);
    use_display(address, [width.into(), height.into()], width.into())
}
