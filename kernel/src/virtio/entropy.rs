use core::ffi::c_int;
use core::hint::spin_loop;
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use capi::export;

use super::ring::Part;
use super::{Device, Queue, READY};
use crate::bindings::registers;
use crate::cpu::msi;
use crate::lock::Lock;
use crate::log;
use crate::shared::Buffer;
use crate::text::Hex;

const ID: u16 = 0x1005;
const BATCH: usize = 64;
const MOST_POLLS: u32 = 5_000_000;

struct Source {
    queue: Queue,
    buffer: Buffer,
    vector: Option<usize>,
}

static SOURCE: Lock<Option<Source>> = Lock::new(None);
static SIGNALS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn count_signal(_: *mut registers) {
    SIGNALS.fetch_add(1, Relaxed);
}

struct Batch {
    bytes: [u8; BATCH],
    len: usize,
}

impl Batch {
    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn start(&self) -> Hex<'_> {
        Hex(&self.bytes[..self.len.min(8)])
    }
}

impl Source {
    fn start() -> Option<Self> {
        let device = Device::find(ID)?;
        device.accept(0);
        let queue = device.queue(0, 1)?;
        let vector = msi::connect(device.pci, 0, Some(count_signal)).filter(|_| device.can_signal(&queue));
        let source = Self { queue, buffer: Buffer::new(BATCH)?, vector };
        device.add_status(READY);
        Some(source)
    }

    fn read(&mut self) -> Option<Batch> {
        let len = self.queue.run(0, &[Part::from_device(&self.buffer, 0..BATCH)])?;
        let mut batch = Batch { bytes: [0; BATCH], len: BATCH.min(len as usize) };
        self.buffer.copy_to(0, &mut batch.bytes);
        (len != 0).then_some(batch)
    }
}

fn test_messages(vector: Option<usize>) {
    let Some(vector) = vector else {
        return log!("[virtio-rng] MSI-X: no MSI-X capability on this device (poll-only)\n");
    };
    for _ in 0..MOST_POLLS {
        if SIGNALS.load(Relaxed) != 0 {
            break;
        }
        spin_loop();
    }
    let (signals, counted) = (SIGNALS.load(Relaxed), msi::count(vector));
    if signals > 0 && counted > 0 {
        log!(
            "[ ok ] virtio-rng MSI-X: queue 0 -> vector {vector:#x}; device signaled it {signals} time(s) \
             (our handler ran, LAPIC-delivered) -- MSI-X OK\n"
        );
    } else {
        log!("[virtio-rng] MSI-X NO INTERRUPT (vec={vector:#x} handler_fires={signals} kernel_count={counted})\n");
    }
}

fn self_test() {
    let mut source = SOURCE.lock();
    let Some(source_now) = &mut *source else {
        drop(source);
        return log!("[virtio-rng] no virtio entropy device found (none attached).\n");
    };
    let (batches, vector) = ([source_now.read(), source_now.read()], source_now.vector);
    drop(source);
    log!("[ ok ] virtio-rng up: hardware entropy source via virtqueue.");
    let [Some(first), Some(second)] = batches else {
        return log!("[virtio-rng] READ FAILED");
    };
    log!(
        "[virtio-rng] batch1 ({} B) first8={} batch2 ({} B) first8={}",
        first.len,
        first.start(),
        second.len,
        second.start()
    );
    let has_bits = first.bytes().iter().any(|&byte| byte != 0);
    let differs = first.bytes() != second.bytes();
    if has_bits && differs {
        log!("[ ok ] virtio-rng entropy OK (nonzero + batch1 != batch2, used ring advanced).\n");
    } else {
        log!("[virtio-rng] ENTROPY MISMATCH (nonzero={has_bits} differ={differs})\n");
    }
    test_messages(vector);
}

export! {
    fn virtio_rng_init() -> c_int {
        let source = Source::start();
        let result = if source.is_some() { 0 } else { -1 };
        *SOURCE.lock() = source;
        result
    }
    fn virtio_rng_selftest() { self_test() }
}
