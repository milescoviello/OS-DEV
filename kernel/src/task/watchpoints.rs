use core::arch::asm;
use core::sync::atomic::AtomicBool;

use super::*;

const PLACES: usize = 4;
const HIT: u64 = 0xF;
const ALL_ENABLED: u64 = 0xFF;
const ALWAYS_SET: u64 = 1 << 10;
const FIRST_KIND: u32 = 16;
const BITS_OF_KIND: u32 = 4;
const PORTS: u64 = 2;
const END_OF_PROGRAMS: u64 = 1 << 47;

/// What Linux calls `u_debugreg`: four addresses, two unused words, what was hit and what is on.
pub const WORDS: usize = 8;
const STATUS: usize = 6;
const CONTROL: usize = 7;

#[derive(Clone, Copy, Debug, Default)]
pub struct Watchpoints {
    addresses: [u64; PLACES],
    status: u64,
    control: u64,
}

static ARE_LOADED: [AtomicBool; MOST_CPUS] = [const { AtomicBool::new(false) }; MOST_CPUS];

impl Watchpoints {
    pub fn word(&self, index: usize) -> u64 {
        match index {
            0..PLACES => self.addresses[index],
            STATUS => self.status,
            CONTROL => self.control,
            _ => 0,
        }
    }

    pub fn set_word(&mut self, index: usize, word: u64) -> Option<()> {
        match index {
            0..PLACES if word < END_OF_PROGRAMS => self.addresses[index] = word,
            STATUS => self.status = word & HIT,
            CONTROL => {
                let kinds = (0..PLACES as u32).map(|place| word >> (FIRST_KIND + place * BITS_OF_KIND) & 3);
                (word >> 32 == 0 && kinds.into_iter().all(|kind| kind != PORTS)).then_some(())?;
                self.control = word & (ALL_ENABLED | 0xFFFF_0000);
            }
            _ => return None,
        }
        Some(())
    }

    fn are_on(&self) -> bool {
        self.control & ALL_ENABLED != 0
    }

    /// The CPU stops before an instruction that is watched, and after an access to data.
    fn is_before_instruction(&self, hit: u64) -> bool {
        let is_code = |place: u32| self.control >> (FIRST_KIND + place * BITS_OF_KIND) & 3 == 0;
        (0..PLACES as u32).any(|place| hit >> place & 1 != 0 && is_code(place))
    }
}

/// # Safety
/// The addresses belong to programs, and interrupts are off.
unsafe fn load(watchpoints: &Watchpoints) {
    let [a, b, c, d] = watchpoints.addresses;
    // SAFETY: passed on to the caller. The kernel has none of its own.
    unsafe {
        asm!("mov dr7, {}", in(reg) ALWAYS_SET, options(nostack, preserves_flags));
        if watchpoints.are_on() {
            asm!("mov dr0, {}", "mov dr1, {}", "mov dr2, {}", "mov dr3, {}", in(reg) a, in(reg) b, in(reg) c, in(reg) d,
                options(nostack, preserves_flags));
            asm!("mov dr7, {}", in(reg) watchpoints.control | ALWAYS_SET, options(nostack, preserves_flags));
        }
    }
}

/// Few tasks have any, and changing these registers is slow.
pub fn load_for(task: &Task) {
    let _interrupts = NoInterrupts::new();
    let are_on = task.watchpoints.are_on();
    if ARE_LOADED[cpu::this()].swap(are_on, Relaxed) || are_on {
        // SAFETY: `set_word` only takes addresses of programs.
        unsafe { load(&task.watchpoints) };
    }
}

pub fn forget_own() {
    with_current((), |task| {
        task.watchpoints = Watchpoints::default();
        load_for(task);
    });
}

pub struct Hit {
    pub address: u64,
    pub is_before_instruction: bool,
}

pub fn take_hit() -> Option<Hit> {
    let status: u64;
    // SAFETY: only reads and clears what the CPU says about its last debug exception.
    unsafe {
        asm!("mov {}, dr6", out(reg) status, options(nomem, nostack, preserves_flags));
        asm!("mov dr6, {}", in(reg) 0u64, options(nomem, nostack, preserves_flags));
    }
    let hit = status & HIT;
    with_current(None, |task| {
        let is_own = hit != 0 && task.watchpoints.are_on();
        is_own.then(|| {
            task.watchpoints.status = hit;
            Hit {
                address: task.watchpoints.addresses[hit.trailing_zeros() as usize],
                is_before_instruction: task.watchpoints.is_before_instruction(hit),
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_memory_of_programs_can_be_watched() {
        let mut watchpoints = Watchpoints::default();
        assert_eq!(watchpoints.set_word(0, 0x4000), Some(()));
        assert_eq!(watchpoints.set_word(1, END_OF_PROGRAMS), None);
        assert_eq!(watchpoints.set_word(4, 0), None);
        assert_eq!(watchpoints.set_word(CONTROL, 0x2_0001), None);
        assert_eq!(watchpoints.set_word(CONTROL, 0xD_0001), Some(()));
        assert!(watchpoints.are_on() && !watchpoints.is_before_instruction(1));
        assert_eq!((watchpoints.word(0), watchpoints.word(CONTROL)), (0x4000, 0xD_0001));
        assert_eq!(watchpoints.set_word(CONTROL, 0xD0_0005), Some(()));
        assert!(watchpoints.is_before_instruction(1) && !watchpoints.is_before_instruction(2));
    }
}
