use crate::cpu::time_stamp;
use crate::lock::Lock;
use crate::port::Port;
use crate::timer;

const HAS_DATA: u8 = 0x01;
const IS_BUSY: u8 = 0x02;
const IS_FROM_MOUSE: u8 = 0x20;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Keyboard,
    Mouse,
}

/// Keys, movements and the answers to commands all come through one port. An answer looks like a key to the
/// keyboard's interrupt, so whoever asks holds the lock until the answer is there.
pub static CONTROLLER: Lock<Controller> = Lock::new(Controller {
    // SAFETY: the ports of the PS/2 controller, which only this structure uses.
    data: unsafe { Port::new(0x60) },
    // SAFETY: as above.
    control: unsafe { Port::new(0x64) },
});

pub struct Controller {
    data: Port<u8>,
    control: Port<u8>,
}

impl Controller {
    fn wait_until(&self, is_ready: impl Fn(u8) -> bool) -> bool {
        /// A device has 20 ms for its answer, and some never answer to commands that they do not know.
        const MOST_MS: u64 = 25;
        const LEAST_CYCLES_PER_MS: u64 = 1_000_000;
        // A look takes a microsecond on a real machine and ten or more in a virtual one, so counting them says little.
        let end = time_stamp() + MOST_MS * timer::cycles_per_ms().max(LEAST_CYCLES_PER_MS);
        loop {
            if is_ready(self.control.read()) {
                return true;
            }
            if time_stamp() > end {
                return false;
            }
        }
    }

    pub fn command(&mut self, byte: u8) {
        self.wait_until(|status| status & IS_BUSY == 0);
        self.control.write(byte);
    }

    pub fn send(&mut self, byte: u8) {
        self.wait_until(|status| status & IS_BUSY == 0);
        self.data.write(byte);
    }

    pub fn answer(&mut self) -> Option<u8> {
        self.wait_until(|status| status & HAS_DATA != 0).then(|| self.data.read())
    }

    pub fn ask(&mut self, command: u8) -> Option<u8> {
        self.command(command);
        self.answer()
    }

    pub fn drop_waiting(&mut self) {
        const MOST_STALE_BYTES: u32 = 16;
        for _ in 0..MOST_STALE_BYTES {
            if self.control.read() & HAS_DATA == 0 {
                return;
            }
            self.data.read();
        }
    }

    pub fn byte_from(&mut self, source: Source) -> Option<u8> {
        let status = self.control.read();
        let from = if status & IS_FROM_MOUSE != 0 { Source::Mouse } else { Source::Keyboard };
        (status & HAS_DATA != 0 && from == source).then(|| self.data.read())
    }
}
