use crate::pci;
use crate::shared::Shared;

const INTEL: u16 = 0x8086;
const DISPLAY: u8 = 0x03;
/// Haswell and Broadwell, by the upper half of the number. Other generations have their registers elsewhere.
const KNOWN: [u8; 5] = [0x04, 0x0A, 0x0C, 0x0D, 0x16];

const PROCESSOR: u64 = 0x4_8000;
const CHIPSET: u64 = 0xC_8000;
const BLOCK: u64 = 0x1000;

const PROCESSOR_ENABLED: usize = 0x250;
const PROCESSOR_LEVEL: usize = 0x254;
const CONTROL: usize = 0x250;
const LEVEL: usize = 0x254;
const IS_ON: u32 = 1 << 31;
const OWN_LEVEL: u32 = 1 << 30;
const LEVEL_BITS: u32 = 0xFFFF;

pub struct Backlight {
    chipset: Shared,
    pub most: u32,
}

impl Backlight {
    /// The level can come from the processor or from the chipset. The firmware may use the first way, and from here on
    /// it is the second.
    pub fn find() -> Option<Self> {
        let is_known = |found: &&pci::Found| {
            let [_, generation] = found.device_id.to_le_bytes();
            found.vendor_id == INTEL && found.class_id == DISPLAY && KNOWN.contains(&generation)
        };
        let start = pci::of(pci::found().iter().find(is_known)?).memory_64(0)?;
        // SAFETY: these are the registers of the graphics chip, and only this driver uses the ones for the light.
        let block = |at: u64| unsafe { Shared::registers(start + at..start + at + BLOCK) };
        let (processor, chipset) = (block(PROCESSOR), block(CHIPSET));
        let control: u32 = chipset.read(CONTROL);
        let most = chipset.read::<u32>(LEVEL) >> 16;
        if control & IS_ON == 0 || most == 0 {
            return None;
        }
        let backlight = Self { chipset, most };
        if control & OWN_LEVEL == 0 && processor.read::<u32>(PROCESSOR_ENABLED) & IS_ON != 0 {
            backlight.set(processor.read::<u32>(PROCESSOR_LEVEL) & LEVEL_BITS);
            backlight.chipset.write(CONTROL, control | OWN_LEVEL);
        }
        Some(backlight)
    }

    pub fn level(&self) -> u32 {
        self.chipset.read::<u32>(LEVEL) & LEVEL_BITS
    }

    pub fn set(&self, level: u32) {
        self.chipset.write(LEVEL, self.most << 16 | level.min(self.most));
    }
}
