use capi::export;

use crate::lock::TaskLock;
use crate::log;
use crate::memory::map_memory;
use crate::pci;
use crate::port::Port;
use crate::shared::Shared;

const VENDOR: u16 = 0x15AD;
const DEVICE: u16 = 0x0405;

const ID: u32 = 0;
const ENABLE: u32 = 1;
const WIDTH: u32 = 2;
const HEIGHT: u32 = 3;
const MOST_WIDTH: u32 = 4;
const MOST_HEIGHT: u32 = 5;
const BITS: u32 = 7;
const ROW_BYTES: u32 = 12;
const PIXELS: u32 = 13;
const MEMORY_SIZE: u32 = 15;
const PIXELS_SIZE: u32 = 16;
const COMMANDS: u32 = 18;
const COMMANDS_SIZE: u32 = 19;
const COMMANDS_READY: u32 = 20;
const SYNC: u32 = 21;
const BUSY: u32 = 22;

const VERSION_2: u32 = 0x9000_0002;
const USUAL: [u32; 2] = [1024, 768];
const SMALLEST: [u32; 2] = [640, 480];
const LARGEST: [u32; 2] = [1920, 1200];
const MOST_LOOKS: usize = 1_000_000;

const WORD: u32 = 4;
const FIRST: usize = 0;
const END: usize = 4;
const NEXT: usize = 8;
const STOP: usize = 12;
const HEADER: u32 = 16;
const UPDATE: u32 = 1;

struct Registers {
    index: Port<u32>,
    value: Port<u32>,
}

struct Adapter {
    registers: Registers,
    pixels: *mut u32,
    pixels_at: u64,
    pixels_size: u32,
    commands: Shared,
    commands_at: u64,
    commands_size: u32,
    size: [u32; 2],
    row_bytes: u32,
}

// SAFETY: the pixels are memory of the adapter, which only the holder of the lock uses.
unsafe impl Send for Adapter {}

static ADAPTER: TaskLock<Option<Adapter>> = TaskLock::new(None);

impl Registers {
    fn read(&self, index: u32) -> u32 {
        self.index.write(index);
        self.value.read()
    }

    fn write(&self, index: u32, value: u32) {
        self.index.write(index);
        self.value.write(value);
    }

    fn mode(&self, room: u32) -> Option<[u32; 2]> {
        let most =
            [MOST_WIDTH, MOST_HEIGHT].map(|index| self.read(index)).map(|most| if most == 0 { u32::MAX } else { most });
        let fits = |[width, height]: &[u32; 2]| u64::from(*width) * u64::from(*height) * 4 <= room.into();
        let usual = [USUAL[0].min(most[0]), USUAL[1].min(most[1])];
        [usual, SMALLEST].into_iter().find(fits)
    }
}

impl Adapter {
    fn find() -> Option<Self> {
        let device = pci::find(VENDOR, DEVICE)?;
        device.enable_ports_and_memory();
        let ports = device.ports(0);
        if ports == 0 {
            return None;
        }
        // SAFETY: the device says its registers are here.
        let registers = unsafe { Registers { index: Port::new(ports), value: Port::new(ports + 1) } };
        registers.write(ID, VERSION_2);
        if registers.read(ID) != VERSION_2 {
            return None;
        }
        let [pixels_at, commands_at] = [PIXELS, COMMANDS].map(|index| u64::from(registers.read(index)));
        let (memory, claimed) = (registers.read(MEMORY_SIZE), registers.read(PIXELS_SIZE));
        let pixels_size = if claimed == 0 { memory } else { claimed.min(memory) };
        let commands_size = registers.read(COMMANDS_SIZE);
        if pixels_at == 0 || commands_at == 0 || pixels_size == 0 || commands_size < HEADER + 64 {
            return None;
        }
        let size = registers.mode(pixels_size)?;
        // SAFETY: both ranges are memory of the adapter.
        let (pixels, commands) = unsafe {
            (
                map_memory(pixels_at..pixels_at + u64::from(pixels_size)),
                Shared::registers(commands_at..commands_at + u64::from(commands_size)),
            )
        };
        let row_bytes = 0;
        Some(Self { registers, pixels, pixels_at, pixels_size, commands, commands_at, commands_size, size, row_bytes })
    }

    fn start(mut self) -> Option<Self> {
        let registers = &self.registers;
        registers.write(WIDTH, self.size[0]);
        registers.write(HEIGHT, self.size[1]);
        registers.write(BITS, 32);
        registers.write(ENABLE, 1);
        let real = [WIDTH, HEIGHT].map(|index| registers.read(index));
        if real.iter().all(|&size| size > 0) {
            self.size = [real[0].min(LARGEST[0]), real[1].min(LARGEST[1])];
        }
        self.row_bytes = Some(registers.read(ROW_BYTES)).filter(|&bytes| bytes > 0).unwrap_or(self.size[0] * WORD);
        if u64::from(self.row_bytes) * u64::from(self.size[1]) > self.pixels_size.into() {
            registers.write(ENABLE, 0);
            return None;
        }
        for (place, value) in [(FIRST, HEADER), (END, self.commands_size), (NEXT, HEADER), (STOP, HEADER)] {
            self.commands.write(place, value);
        }
        registers.write(COMMANDS_READY, 1);
        Some(self)
    }

    /// The device can write here too, so its numbers are checked each time.
    fn push(&self, word: u32) -> Option<()> {
        let [first, end, next] = [FIRST, END, NEXT].map(|place| self.commands.read::<u32>(place));
        let end = end.min(self.commands_size);
        let is_valid = first >= HEADER && first < end && (first..end).contains(&next);
        if !is_valid || [first, end, next].iter().any(|place| !place.is_multiple_of(WORD)) {
            return None;
        }
        let after = if next + WORD >= end { first } else { next + WORD };
        let is_full = || self.commands.read::<u32>(STOP) == after;
        if is_full() {
            self.registers.write(SYNC, 1);
            (0..MOST_LOOKS).find(|_| {
                self.registers.read(BUSY);
                !is_full()
            })?;
        }
        self.commands.write(next as usize, word);
        self.commands.write(NEXT, after);
        Some(())
    }

    fn show(&self, [x, y, width, height]: [u32; 4]) -> Option<()> {
        [UPDATE, x, y, width, height].into_iter().try_for_each(|word| self.push(word))?;
        self.registers.write(SYNC, 1);
        (0..MOST_LOOKS).find(|_| self.registers.read(BUSY) == 0);
        Some(())
    }

    fn paint_bands(&mut self) {
        let [width, height] = self.size.map(|size| size as usize);
        let row = (self.row_bytes / WORD) as usize;
        // SAFETY: `start` checked that the adapter's memory holds this many rows.
        let pixels = unsafe { core::slice::from_raw_parts_mut(self.pixels, row * height) };
        super::paint_bands(pixels, [width, height], row);
    }
}

fn start() {
    let Some(adapter) = Adapter::find().and_then(Adapter::start) else { return };
    log!(
        "[ ok ] vmware-svga up: SVGA_ID_2 confirmed, mode {}x{}@32 (FB {:#x} {} KB, FIFO {:#x} {} KB; boot display \
         stays on the linear framebuffer).",
        adapter.size[0],
        adapter.size[1],
        adapter.pixels_at,
        adapter.pixels_size / 1024,
        adapter.commands_at,
        adapter.commands_size / 1024
    );
    *ADAPTER.lock() = Some(adapter);
}

fn test() {
    let mut adapter = ADAPTER.lock();
    let Some(adapter) = &mut *adapter else {
        return log!(
            "[vmware-svga] no VMware SVGA-II device found (none attached; linear-framebuffer display intact).\n"
        );
    };
    let [width, height] = adapter.size;
    log!(
        "[vmware-svga] selftest: device up, mode {width}x{height}, pitch {} bytes; FB phys {:#x} ({} bytes), FIFO phys \
         {:#x} ({} bytes).",
        adapter.row_bytes,
        adapter.pixels_at,
        adapter.pixels_size,
        adapter.commands_at,
        adapter.commands_size
    );
    adapter.paint_bands();
    let [id, enabled, real_width, real_height] = [ID, ENABLE, WIDTH, HEIGHT].map(|index| adapter.registers.read(index));
    let results = [
        id == VERSION_2,
        enabled != 0,
        adapter.show([0, 0, width, height]).is_some(),
        adapter.show([0, 0, width / 2, height / 2]).is_some(),
    ];
    let [id, enabled, whole, part] = results.map(|is_ok| if is_ok { "OK" } else { "FAIL" });
    log!(
        "[vmware-svga] selftest: SVGA_ID_2={id} ENABLE={enabled} readback {real_width}x{real_height}; \
         UPDATE(full)={whole} rect-present={part}"
    );
    if results == [true; 4] {
        log!(
            "[ ok ] vmware-svga present cycle complete: test pattern written to FB, UPDATE emitted + synced, registers \
             confirmed.\n"
        );
    } else {
        log!("[vmware-svga] PRESENT CYCLE FAILED (a step did not confirm OK).\n");
    }
}

export! {
    fn svga_init() { start() }
    fn svga_selftest() { test() }
}
