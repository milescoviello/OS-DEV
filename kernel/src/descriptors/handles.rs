use alloc::sync::Arc;
use core::ffi::c_int;
use core::fmt::{self, Write};

use super::kinds::{Caller, File, NoCount, Step};
use super::polling::Again;
use crate::camera::Handle;
use crate::console;
use crate::guests;
use crate::processes::{Process, wait};
use crate::render_node::{self, Node};
use crate::usb::xhci::programs::Device;
use crate::window::{console as window, write_to};

pub struct Console;

pub struct Program(pub c_int);

pub struct Buffer(pub Arc<render_node::Buffer>);

pub fn print(process: Process, data: &[u8]) {
    match process.shown_in() {
        Some(other) => write_to(other, data),
        None => console::write(data),
    }
}

impl File for Console {
    fn read(&self, by: Caller, out: &mut [u8]) -> Step {
        const LOOK_AGAIN_MS: u64 = 10;
        match window::read_waiting_keys(by.process, out) {
            Some(len) => Step::Done(Ok(len)),
            None => Step::LookAgain { after_ms: LOOK_AGAIN_MS },
        }
    }

    fn write(&self, by: Caller, data: &[u8]) -> Step {
        print(by.process, data);
        Step::Done(Ok(data.len()))
    }

    fn can_read(&self, process: Process) -> bool {
        window::waiting_keys(process) > 0
    }

    fn can_write(&self, _: Process) -> bool {
        true
    }

    fn unread(&self, process: Process) -> Result<usize, NoCount> {
        Ok(window::waiting_keys(process))
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        out.write_str("console")
    }
}

impl File for guests::Handle {
    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        out.write_str(self.name())
    }
}

impl File for Program {
    fn can_read(&self, _: Process) -> bool {
        Process::find(self.0).is_none_or(Process::has_ended)
    }

    fn hear(&self, _: u32, joins: bool) -> Again {
        wait::hear_of_ends(joins);
        Again::WhenWoken
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "process {}", self.0)
    }
}

impl File for Node {
    fn is_polled(&self) -> bool {
        false
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "graphics node {}", self.number())
    }
}

impl File for Buffer {
    fn is_polled(&self) -> bool {
        false
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "graphics buffer of {} bytes", self.0.bytes())
    }
}

impl File for Handle {
    fn can_read(&self, _: Process) -> bool {
        self.has_picture()
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "camera")
    }
}

impl File for Device {
    fn can_write(&self, _: Process) -> bool {
        self.has_done() || !self.is_there()
    }

    fn print(&self, out: &mut dyn Write) -> fmt::Result {
        write!(out, "USB device {}", self.number)
    }
}
