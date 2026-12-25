use core::ffi::c_int;

use capi::export;

use super::ring::Part;
use super::{Device, Queue, READY};
use crate::lock::Lock;
use crate::log;
use crate::shared::Buffer;

const ID: u16 = 0x1003;
const INPUT: u16 = 0;
const OUTPUT: u16 = 1;
const MESSAGE: &[u8] = b"hello from OS-DEV virtio-console (M1260)\n";

struct Console {
    output: Queue,
    buffer: Buffer,
}

static CONSOLE: Lock<Option<Console>> = Lock::new(None);

impl Console {
    fn start() -> Option<Self> {
        let device = Device::find(ID)?;
        device.accept(0);
        device.queue(INPUT, 1)?;
        let console = Self { output: device.queue(OUTPUT, 1)?, buffer: Buffer::new(MESSAGE.len())? };
        device.add_status(READY);
        Some(console)
    }

    fn greet(&mut self) -> bool {
        self.buffer.copy_from(0, MESSAGE);
        self.output.run(0, &[Part::to_device(&self.buffer, 0..MESSAGE.len())]).is_some()
    }
}

export! {
    fn virtio_console_init() -> c_int {
        let console = Console::start();
        let result = if console.is_some() { 0 } else { -1 };
        *CONSOLE.lock() = console;
        result
    }
    fn virtio_console_selftest() {
        let is_sent = CONSOLE.lock().as_mut().map(Console::greet);
        match is_sent {
            None => log!("[virtio-console] no virtio console device found (none attached).\n"),
            Some(true) => log!(
                "[ ok ] virtio-console up: wrote {} bytes out the transmit virtqueue (host chardev sink received them).\n",
                MESSAGE.len()
            ),
            Some(false) => log!("[virtio-console] WRITE FAILED\n"),
        }
    }
}
