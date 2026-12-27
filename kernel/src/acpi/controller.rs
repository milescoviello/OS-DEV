use crate::port::Port;
use crate::timer::poll;

const HAS_ANSWER: u8 = 1 << 0;
const IS_BUSY: u8 = 1 << 1;
const HAS_EVENT: u8 = 1 << 5;

const READ: u8 = 0x80;
const WRITE: u8 = 0x81;
const NEXT_EVENT: u8 = 0x84;
const MOST_MS: u64 = 500;

pub struct Controller {
    data: Port<u8>,
    control: Port<u8>,
}

impl Controller {
    pub fn new([data, control]: [u16; 2]) -> Self {
        // SAFETY: the firmware names these as the ports of the controller, and only the task of this module uses them.
        let port = |address| unsafe { Port::new(address) };
        Self { data: port(data), control: port(control) }
    }

    fn wait(&self, bit: u8, is_set: bool) -> Option<()> {
        poll(MOST_MS, || ((self.control.read() & bit != 0) == is_set).then_some(()))
    }

    fn command(&self, command: u8) -> Option<()> {
        self.wait(IS_BUSY, false)?;
        self.control.write(command);
        self.wait(IS_BUSY, false)
    }

    fn send(&self, byte: u8) -> Option<()> {
        self.data.write(byte);
        self.wait(IS_BUSY, false)
    }

    fn answer(&self) -> Option<u8> {
        self.wait(HAS_ANSWER, true)?;
        Some(self.data.read())
    }

    pub fn read(&self, address: u8) -> Option<u8> {
        self.command(READ)?;
        self.send(address)?;
        self.answer()
    }

    pub fn write(&self, address: u8, value: u8) -> Option<()> {
        self.command(WRITE)?;
        self.send(address)?;
        self.send(value)
    }

    pub fn next_event(&self) -> Option<u8> {
        if self.control.read() & HAS_EVENT == 0 {
            return None;
        }
        self.command(NEXT_EVENT)?;
        self.answer().filter(|&event| event != 0)
    }
}
