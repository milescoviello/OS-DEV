use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

use crate::memory::frames::Frame;
use crate::memory::{PAGE, window};

pub const PAGES: usize = 2;
const DATA: usize = PAGE as usize;
/// The page has room for more, but kernel stacks are small.
pub const MOST_AT_ONCE: usize = 1024;

const WANTS_WINDOW: usize = 0;
const LEAVES_AT_ONCE: usize = 1;
const REASON: usize = 8;
const IS_READY: usize = 12;
const INTERRUPTS_ARE_ON: usize = 13;
const PRIORITY: usize = 16;
const APIC_BASE: usize = 24;
const DETAILS: usize = 32;
const DEVICE_DATA: usize = 40;

#[derive(Clone, Copy, Debug)]
pub enum Leaving {
    Port { is_out: bool, bytes: u8, port: u16, count: u32 },
    Halt,
    Device { address: u64, bytes: u32, value: u64, is_write: bool },
    WindowIsOpen,
    Shutdown,
    EntryFailed { reason: u64 },
    Interrupted,
    PriorityChanged,
    Unknown { kind: u32, details: [u64; 2] },
}

/// `struct kvm_run`, which the program has mapped and can change at any time.
pub struct SharedPage([Frame; PAGES]);

impl SharedPage {
    pub fn new() -> Option<Self> {
        Some(Self([Frame::zeroed()?, Frame::zeroed()?]))
    }

    pub fn page(&self, index: u64) -> Option<Frame> {
        Frame::shared(self.0.get(usize::try_from(index).ok()?)?.address())
    }

    fn byte(&self, at: usize) -> &AtomicU8 {
        let page = &self.0[at / PAGE as usize];
        // SAFETY: the page belongs to this value, and everybody changes it byte by byte.
        unsafe { &*window::<AtomicU8>(page.address()).add(at % PAGE as usize) }
    }

    fn put(&self, at: usize, bytes: &[u8]) {
        bytes.iter().zip(at..).for_each(|(&byte, at)| self.byte(at).store(byte, Relaxed));
    }

    fn word(&self, at: usize) -> u64 {
        u64::from_le_bytes(core::array::from_fn(|index| self.byte(at + index).load(Relaxed)))
    }

    pub fn wants_window(&self) -> bool {
        self.byte(WANTS_WINDOW).load(Relaxed) != 0
    }

    pub fn leaves_at_once(&self) -> bool {
        self.byte(LEAVES_AT_ONCE).load(Relaxed) != 0
    }

    pub fn priority(&self) -> u64 {
        self.word(PRIORITY)
    }

    pub fn device_data(&self) -> u64 {
        self.word(DEVICE_DATA)
    }

    pub fn put_data(&self, data: &[u8]) {
        self.put(DATA, &data[..data.len().min(MOST_AT_ONCE)]);
    }

    pub fn data(&self, out: &mut [u8]) {
        out.iter_mut().zip(DATA..DATA + MOST_AT_ONCE).for_each(|(byte, at)| *byte = self.byte(at).load(Relaxed));
    }

    pub fn show_state(&self, is_ready: bool, interrupts_are_on: bool, priority: u64, apic_base: u64) {
        self.put(IS_READY, &[is_ready.into()]);
        self.put(INTERRUPTS_ARE_ON, &[interrupts_are_on.into()]);
        self.put(PRIORITY, &priority.to_le_bytes());
        self.put(APIC_BASE, &apic_base.to_le_bytes());
    }

    pub fn leave(&self, leaving: Leaving) {
        let mut details = [0; 40];
        let number: u32 = match leaving {
            Leaving::Port { is_out, bytes, port, count } => {
                (details[0], details[1]) = (is_out.into(), bytes);
                details[2..4].copy_from_slice(&port.to_le_bytes());
                details[4..8].copy_from_slice(&count.to_le_bytes());
                details[8..16].copy_from_slice(&(DATA as u64).to_le_bytes());
                2
            }
            Leaving::Halt => 5,
            Leaving::Device { address, bytes, value, is_write } => {
                details[..8].copy_from_slice(&address.to_le_bytes());
                details[8..16].copy_from_slice(&value.to_le_bytes());
                details[16..20].copy_from_slice(&bytes.to_le_bytes());
                details[20] = is_write.into();
                6
            }
            Leaving::WindowIsOpen => 7,
            Leaving::Shutdown => 8,
            Leaving::EntryFailed { reason } => {
                details[..8].copy_from_slice(&reason.to_le_bytes());
                9
            }
            Leaving::Interrupted => 10,
            Leaving::PriorityChanged => 11,
            Leaving::Unknown { kind, details: more } => {
                details[..4].copy_from_slice(&kind.to_le_bytes());
                details[4..8].copy_from_slice(&2_u32.to_le_bytes());
                details[8..16].copy_from_slice(&more[0].to_le_bytes());
                details[16..24].copy_from_slice(&more[1].to_le_bytes());
                17
            }
        };
        self.put(REASON, &number.to_le_bytes());
        self.put(DETAILS, &details);
    }
}
