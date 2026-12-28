mod chip_requests;
mod chips;
mod cpu;
mod emulation;
mod exits;
mod memory;
mod registers;
mod requests;
mod run;
mod seat;
mod session;
mod shared_page;
mod support;

use alloc::sync::Arc;

use crate::memory::frames::Frame;
use cpu::Cpu;
use memory::Machine;
pub use memory::stop_for_fork;
pub use requests::{Made, RUN, control};

pub const PATH: &[u8] = b"/dev/kvm";
const MOST_CPUS_OF_ONE: u32 = 16;

pub enum Handle {
    System,
    Machine(Arc<Machine>),
    Cpu(Arc<Cpu>),
}

pub fn are_possible() -> bool {
    support::support().is_some()
}

impl Handle {
    pub fn open() -> Option<Self> {
        are_possible().then_some(Self::System)
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::System => "kvm",
            Self::Machine(_) => "kvm-vm",
            Self::Cpu(_) => "kvm-vcpu",
        }
    }

    pub fn page(&self, index: u64) -> Option<Frame> {
        match self {
            Self::Cpu(cpu) => cpu.page.page(index),
            Self::System | Self::Machine(_) => None,
        }
    }
}
