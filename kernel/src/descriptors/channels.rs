use core::ffi::c_int;
use core::fmt::{self, Write};

use super::epoll;
use super::kinds::{Caller, FAILED, File, HAS_FAILED, HUNG_UP, Kind, NoCount, Refusal, Step, TO_WRITE};
use super::polling::Again;
use crate::files::{binds, watch};
use crate::ipc::{pipe, terminal};
use crate::processes::Process;
use crate::signals::{self, BROKEN_PIPE, READS_BEHIND, WRITES_BEHIND};

pub struct Pipe {
    index: usize,
    is_write_end: bool,
    others_before: u32,
}

/// Of a named pipe that a program opened to read and to write. Such a program never waits for another one.
pub struct BothEnds {
    reader: Pipe,
    writer: Pipe,
}

pub struct Terminal(pub(super) c_int);

pub struct Watches(usize);

impl Pipe {
    pub fn pair(keeps_packets: bool) -> Option<[Self; 2]> {
        const NEVER: u32 = u32::MAX;
        let index = pipe::new(false)?;
        let ends = [false, true].map(|is_write_end| Self { index, is_write_end, others_before: NEVER });
        if keeps_packets {
            pipe::keep_packets_apart(index, true)?;
        }
        Some(ends)
    }

    pub fn open(index: usize, is_write_end: bool) -> Self {
        let others_before = pipe::times_opened(index, !is_write_end);
        pipe::open_end(index, is_write_end);
        Self { index, is_write_end, others_before }
    }

    pub fn has_met_other_end(&self) -> bool {
        let other = !self.is_write_end;
        pipe::count(self.index, other) > 0 || pipe::times_opened(self.index, other) != self.others_before
    }

    pub fn is_write_end(&self) -> bool {
        self.is_write_end
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn end_to(&self, writes: bool) -> Option<usize> {
        (self.is_write_end == writes).then_some(self.index)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        pipe::close_end(self.index, self.is_write_end);
    }
}

impl File for Pipe {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        self.end_to(false).map_or(FAILED, |index| pipe::read(index, out, by.wait))
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        let Some(index) = self.end_to(true) else { return FAILED };
        let step = pipe::write(index, data, by.wait);
        match step {
            Step::Done(Err(_)) => signals::send_or_end(by.process, BROKEN_PIPE),
            Step::Done(Ok(1..)) | Step::Blocked { moved: 1.. } => {
                epoll::signal_change(|kind| matches!(kind, Kind::Pipe(other) if other.end_to(false) == Some(index)));
            }
            _ => {}
        }
        step
    }

    fn can_read(&self, _: Process) -> bool {
        !self.is_write_end && pipe::can_read(self.index)
    }

    fn can_write(&self, _: Process) -> bool {
        self.is_write_end && pipe::can_write(self.index)
    }

    fn is_only_ended(&self) -> bool {
        !self.is_write_end && pipe::unread(self.index) == Some(0)
    }

    fn ended(&self) -> u32 {
        let is_alone = pipe::count(self.index, !self.is_write_end) == 0;
        match (is_alone, self.is_write_end) {
            (true, true) => HAS_FAILED,
            (true, false) if self.has_met_other_end() => HUNG_UP,
            _ => 0,
        }
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        pipe::unread(self.index).ok_or(NoCount::NotKept)
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        pipe::hear(self.index, self.is_write_end, joins);
        Again::WhenWoken
    }

    fn times_changed(&self) -> u32 {
        pipe::times_changed(self.index, self.is_write_end)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "{} end of ", if self.is_write_end { "write" } else { "read" })?;
        pipe::print(self.index, out)
    }
}

impl BothEnds {
    pub fn open(index: usize) -> Self {
        let [reader, writer] = [false, true].map(|is_write_end| Pipe::open(index, is_write_end));
        Self { reader, writer }
    }

    pub fn index(&self) -> usize {
        self.reader.index
    }
}

impl File for BothEnds {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        self.reader.read(by, out)
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        self.writer.write(by, data)
    }

    fn can_read(&self, process: Process) -> bool {
        self.reader.can_read(process)
    }

    fn can_write(&self, process: Process) -> bool {
        self.writer.can_write(process)
    }

    fn unread(&self, process: Process) -> Result<usize, NoCount> {
        self.reader.unread(process)
    }

    fn hear(&self, wanted: u32, joins: bool) -> Again {
        self.reader.hear(wanted, joins).min(self.writer.hear(wanted, joins))
    }

    fn times_changed(&self) -> u32 {
        self.reader.times_changed().wrapping_add(self.writer.times_changed())
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "both ends of ")?;
        pipe::print(self.index(), out)
    }
}

impl Terminal {
    pub fn open() -> Option<Self> {
        let number = terminal::open_as_linux()?;
        terminal::give_away(number);
        Some(Self(number))
    }

    pub fn open_program_side(terminal: usize) -> Option<Self> {
        terminal::open_program_side(terminal).map(Self)
    }

    pub fn number(&self) -> c_int {
        self.0
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        terminal::close(self.0);
    }
}

impl File for Terminal {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        if terminal::is_behind(by.process, self.0, false)
            && let Some(refusal) = signals::refuse_behind(by.process, READS_BEHIND)
        {
            return Step::Done(Err(refusal));
        }
        terminal::read(self.0, out, by.wait)
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        if terminal::is_behind(by.process, self.0, true)
            && let Some(refusal) = signals::refuse_behind(by.process, WRITES_BEHIND)
        {
            return Step::Done(Err(refusal));
        }
        let step = terminal::write_all(self.0, data, by.wait);
        if matches!(step, Step::Done(Ok(1..)) | Step::Blocked { moved: 1.. }) {
            epoll::signal_change(|kind| matches!(kind, Kind::Terminal(other) if other.0 == self.0 ^ 1));
        }
        step
    }

    fn can_read(&self, _: Process) -> bool {
        terminal::can_read(self.0)
    }

    fn can_write(&self, _: Process) -> bool {
        terminal::can_write(self.0)
    }

    fn ended(&self) -> u32 {
        match (terminal::is_other_side_open(self.0), self.0 % 2 == 1) {
            (true, _) => 0,
            (false, true) => HUNG_UP | HAS_FAILED,
            (false, false) => HUNG_UP,
        }
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        terminal::unread(self.0).ok_or(NoCount::NotKept)
    }

    fn hear(&self, wanted: u32, joins: bool) -> Again {
        terminal::hear(self.0, wanted & TO_WRITE != 0, joins);
        Again::WhenWoken
    }

    fn times_changed(&self) -> u32 {
        terminal::times_changed(self.0)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        let side = if self.0 & 1 == 0 { "window" } else { "program" };
        write!(out, "terminal {} {side} side", self.0 / 2)
    }
}

impl Watches {
    pub fn new() -> Option<Self> {
        watch::new().map(Self)
    }

    pub fn add(&self, path: &[u8], mask: u32) -> Option<Result<c_int, watch::Refused>> {
        watch::add(self.0, binds::resolve(path).ok()?.bytes(), mask)
    }

    pub fn remove(&self, id: c_int) -> Option<()> {
        watch::remove(self.0, id)
    }
}

impl Drop for Watches {
    fn drop(&mut self) {
        watch::end(self.0);
    }
}

impl File for Watches {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        match watch::read(self.0, out, by.wait) {
            Some(watch::Taken::Bytes(len)) => Step::Done(Ok(len)),
            Some(watch::Taken::Nothing) => Step::Blocked { moved: 0 },
            Some(watch::Taken::NoRoom) => Step::Done(Err(Refusal::NotPossible)),
            None => FAILED,
        }
    }

    fn can_read(&self, _: Process) -> bool {
        watch::unread(self.0).is_some_and(|unread| unread > 0)
    }

    fn unread(&self, _: Process) -> Result<usize, NoCount> {
        watch::unread(self.0).ok_or(NoCount::NotKept)
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        watch::hear(joins);
        Again::WhenWoken
    }

    fn times_changed(&self) -> u32 {
        watch::times_changed()
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "watches {} unread={:?}", self.0, watch::unread(self.0))
    }
}
