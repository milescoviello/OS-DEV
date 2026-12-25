use core::ffi::c_int;
use core::fmt::{self, Write};

use super::kinds::{Caller, File, NoCount, Step};
use crate::bindings::{drm_close_node, drm_open_node};
use crate::console;
use crate::processes::Process;
use crate::window::{console as window, write_to};

pub struct Console;

pub struct Program(pub c_int);

pub struct Node(c_int);

pub struct Buffer(pub u32);

impl File for Console {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        const LOOK_AGAIN_MS: u64 = 10;
        match window::read_waiting_keys(by.process.as_ptr(), out) {
            Some(len) => Step::Done(Ok(len)),
            None => Step::LookAgain { after_ms: LOOK_AGAIN_MS },
        }
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        let other = by.process.get(|program| program.out_to);
        if other.is_null() {
            console::write(data)
        } else {
            write_to(other, data)
        }
        Step::Done(Ok(data.len()))
    }

    fn can_read(&self, process: Process) -> bool {
        window::waiting_keys(process.as_ptr()) > 0
    }

    fn can_write(&self, _: Process) -> bool {
        true
    }

    fn unread(&self, process: Process) -> Result<usize, NoCount> {
        Ok(window::waiting_keys(process.as_ptr()))
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        out.write_str("console")
    }
}

impl File for Program {
    fn can_read(&self, _: Process) -> bool {
        Process::find(self.0).is_none_or(Process::has_ended)
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "process {}", self.0)
    }
}

impl Node {
    pub fn open() -> Option<Self> {
        // SAFETY: takes nothing.
        let number = unsafe { drm_open_node() };
        (number >= 0).then_some(Self(number))
    }

    pub fn number(&self) -> c_int {
        self.0
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        // SAFETY: this descriptor opened the node.
        unsafe { drm_close_node(self.0) };
    }
}

impl File for Node {
    fn is_polled(&self) -> bool {
        false
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "graphics node {}", self.0)
    }
}

impl File for Buffer {
    fn is_polled(&self) -> bool {
        false
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "graphics buffer {}", self.0)
    }
}
