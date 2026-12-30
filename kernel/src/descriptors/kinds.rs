use core::ffi::{c_int, c_long};
use core::fmt::{self, Write};

use super::channels::{BothEnds, Pipe, Terminal, Watches};
use super::epoll::Epoll;
use super::event::{Event, Timer};
use super::file::{MemoryFile, RegularFile};
use super::handles::{Buffer, Console, Program};
use super::pcm;
use super::polling::Again;
use super::signal_file::Signals;
use super::sockets::Socket;
use super::sound::Sound;
use super::transfer::Slow;
use crate::camera;
use crate::guests;
use crate::processes::Process;
use crate::render_node::Node;
use crate::usb::xhci::programs;
use crate::user::NotMapped;
use crate::wait::Wait;

pub type Outcome = Result<usize, Refusal>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Failed,
    IsFull,
    TryAgain,
    IsDirectory,
    PeerIsGone,
    IsReset,
    TimedOut,
    Unreachable,
    HungUp,
    Interrupted,
    StopsFirst,
    TooLong,
    IsTaken,
    NotConnected,
    NobodyThere,
    OtherKind,
    NoDestination,
    NotPossible,
}

pub enum Step {
    Done(Outcome),
    /// The task has joined those that are woken when it can go on.
    Blocked {
        moved: usize,
    },
    /// Nothing wakes a task that waits for this.
    LookAgain {
        after_ms: u64,
    },
    /// The task hears of changes, and has to look again at this time if nothing wakes it.
    Hearing {
        again: Again,
    },
    Slow(Slow),
}

pub const FAILED: Step = Step::Done(Err(Refusal::Failed));

#[derive(Clone, Copy)]
pub struct Caller {
    pub process: Process,
    pub wait: Wait,
}

pub enum NoCount {
    NotKept,
    NotConnected,
}

impl From<NotMapped> for Refusal {
    fn from(_: NotMapped) -> Self {
        Self::Failed
    }
}

impl Refusal {
    pub fn code(self) -> c_long {
        match self {
            Self::Failed | Self::IsFull => -1,
            Self::TryAgain => -11,
            Self::IsDirectory => -21,
            Self::PeerIsGone => -32,
            Self::IsReset => -104,
            Self::TimedOut => -110,
            Self::Unreachable => -101,
            Self::HungUp => -5,
            Self::Interrupted | Self::StopsFirst => -4,
            Self::TooLong => -90,
            Self::IsTaken => -98,
            Self::NotConnected => -107,
            Self::NobodyThere => -111,
            Self::OtherKind => -91,
            Self::NoDestination => -89,
            Self::NotPossible => -22,
        }
    }
}

pub const TO_READ: u32 = 0x1;
pub const TO_WRITE: u32 = 0x4;
pub const HAS_FAILED: u32 = 0x8;
pub const HUNG_UP: u32 = 0x10;
pub const PEER_WRITES_NO_MORE: u32 = 0x2000;

pub trait File {
    fn read(&self, _by: Caller, _out: &mut [u8]) -> Step {
        FAILED
    }

    fn write(&self, _by: Caller, _data: &[u8]) -> Step {
        FAILED
    }

    fn is_polled(&self) -> bool {
        true
    }

    fn can_read(&self, _process: Process) -> bool {
        false
    }

    fn can_write(&self, _process: Process) -> bool {
        false
    }

    fn ended(&self) -> u32 {
        0
    }

    fn hear(&self, _wanted: u32, _joins: bool) -> Again {
        Again::Soon
    }

    /// Moves when there is something new, for those that ask only for changes.
    fn times_changed(&self) -> u32 {
        0
    }

    fn is_only_ended(&self) -> bool {
        false
    }

    fn unread(&self, _process: Process) -> Result<usize, NoCount> {
        Err(NoCount::NotKept)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result;
}

pub enum Kind {
    Pipe(Pipe),
    BothEnds(BothEnds),
    File(RegularFile),
    Memory(MemoryFile),
    Timer(Timer),
    Signals(Signals),
    Event(Event),
    Epoll(Epoll),
    Program(Program),
    Watches(Watches),
    Socket(Socket),
    Terminal(Terminal),
    Console(Console),
    Node(Node),
    Buffer(Buffer),
    Sound(Sound),
    Pcm(pcm::Device),
    Mixer(pcm::Mixer),
    Camera(camera::Handle),
    Usb(programs::Device),
    Guests(guests::Handle),
}

impl Kind {
    pub fn file(&self) -> &dyn File {
        match self {
            Self::Pipe(file) => file,
            Self::BothEnds(file) => file,
            Self::File(file) => file,
            Self::Memory(file) => file,
            Self::Timer(file) => file,
            Self::Signals(file) => file,
            Self::Event(file) => file,
            Self::Epoll(file) => file,
            Self::Program(file) => file,
            Self::Watches(file) => file,
            Self::Socket(file) => file,
            Self::Terminal(file) => file,
            Self::Console(file) => file,
            Self::Node(file) => file,
            Self::Buffer(file) => file,
            Self::Sound(file) => file,
            Self::Pcm(file) => file,
            Self::Mixer(file) => file,
            Self::Camera(file) => file,
            Self::Usb(file) => file,
            Self::Guests(file) => file,
        }
    }

    pub fn number(&self) -> c_int {
        match self {
            Self::Pipe(_) | Self::BothEnds(_) => 1,
            Self::File(_) => 2,
            Self::Memory(_) => 3,
            Self::Timer(_) => 4,
            Self::Signals(_) => 20,
            Self::Event(_) => 5,
            Self::Epoll(_) => 6,
            Self::Program(_) => 7,
            Self::Watches(_) => 8,
            Self::Socket(socket) => socket.kind_number(),
            Self::Terminal(_) => 11,
            Self::Console(_) => 14,
            Self::Node(_) => 17,
            Self::Buffer(_) => 18,
            Self::Sound(_) => 19,
            Self::Pcm(_) => 22,
            Self::Mixer(_) => 23,
            Self::Camera(_) => 24,
            Self::Usb(_) => 25,
            Self::Guests(_) => 26,
        }
    }
}
