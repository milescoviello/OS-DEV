use core::ops::Range;

use super::AREA;
use super::heap::HEAP;
use crate::processes::Process;

pub const STACK_SIZE: u64 = 16 << 20;

pub struct Layout {
    pub stack: Range<u64>,
    pub area: Range<u64>,
    pub more_area: Range<u64>,
    can_be_asked_for: [Range<u64>; 3],
}

const LOWEST: u64 = 0x1_0000;
const TIME_PAGE: u64 = 0x8000_0000;
const OF_NATIVE_STACK: Range<u64> = 0x5000_1000..0x5000_1000 + STACK_SIZE;

pub static NATIVE: Layout = Layout {
    stack: OF_NATIVE_STACK,
    area: AREA,
    more_area: AREA,
    can_be_asked_for: [LOWEST..HEAP.start, OF_NATIVE_STACK.end..TIME_PAGE, AREA],
};

pub const LINUX_IMAGE: u64 = 0x5555_5555_4000;
pub const LINUX_LINKER: u64 = 0x7F00_1000_0000;
const LINUX_END: u64 = 0x7FFF_F000_0000;

/// Linux has programs and their stacks at such addresses, and programs that want a fixed place take one further down.
pub static LINUX: Layout = Layout {
    stack: 0x7F00_1E00_0000..0x7F00_1E00_0000 + STACK_SIZE,
    area: 0x7F00_2000_0000..LINUX_END,
    more_area: 0x2000_0000_0000..0x5500_0000_0000,
    can_be_asked_for: [LOWEST..LINUX_END, 0..0, 0..0],
};

impl Layout {
    pub fn of(process: Process) -> &'static Self {
        if process.is_linux() { &LINUX } else { &NATIVE }
    }

    pub fn allows(&self, range: &Range<u64>) -> bool {
        self.can_be_asked_for.iter().any(|area| area.start <= range.start && range.end <= area.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_only_get_places_that_are_theirs() {
        let allows = |layout: &Layout, start: u64, end: u64| layout.allows(&(start..end));
        assert!(allows(&LINUX, 0x4000_0000, 0x6000_0000) && allows(&LINUX, 0xC0_0000_0000, 0xC0_0400_0000));
        assert!(allows(&LINUX, 0x7FFF_7000, 0x1000_7FFF_8000) && !allows(&NATIVE, 0x8000_0000, 0x8000_1000));
        assert!(!allows(&NATIVE, 0x4000_0000, 0x6000_0000) && allows(&NATIVE, 0xC0_0000_0000, 0xC0_0400_0000));
        for layout in [&NATIVE, &LINUX] {
            assert!(!allows(layout, 0, 0x2_0000));
            assert!(!allows(layout, 0x7FFF_F000_0000, 0x7FFF_F000_1000) && allows(layout, 0x1_0000, 0x2_0000));
        }
    }
}
