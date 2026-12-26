mod commands;
mod programs;

pub use commands::Transfer;
pub use programs::*;

use alloc::vec::Vec;

use crate::lock::TaskLock;
use crate::log;
use crate::once::Once;
use crate::pci;
use crate::shared::{Buffer, Shared};
use crate::timer::poll;
use crate::virtio::ring::{Part, Ring};

const VENDOR: u16 = 0x1AF4;
const DEVICES: [u16; 2] = [0x1050, 0x1010];

const VENDOR_CAPABILITY: u8 = 0x09;
const COMMON: u8 = 1;
const NOTIFY: u8 = 2;
const INTERRUPT: u8 = 3;
const SETTINGS: u8 = 4;

const FEATURE_SELECT: usize = 0x00;
const OFFERED_FEATURES: usize = 0x04;
const ACCEPT_SELECT: usize = 0x08;
const ACCEPTED_FEATURES: usize = 0x0C;
const STATUS: usize = 0x14;
const QUEUE: usize = 0x16;
const QUEUE_SIZE: usize = 0x18;
const QUEUE_ENABLE: usize = 0x1C;
const QUEUE_NOTIFY: usize = 0x1E;
const QUEUE_ADDRESSES: usize = 0x20;

const NOTICED: u8 = 0x01;
const HAS_DRIVER: u8 = 0x02;
const READY: u8 = 0x04;
const FEATURES_OK: u8 = 0x08;
const FAILED: u8 = 0x80;

const HAS_3D: u32 = 1;
const VERSION_1: u32 = 1;
const MOST_IN_QUEUE: u16 = 256;
const RESET_MS: u64 = 1000;
const ANSWER_MS: u64 = 5000;

const HEADER: usize = 24;
const REQUEST_ROOM: usize = 128 * 1024;
const ANSWER_ROOM: usize = 8192;

struct Registers {
    common: Shared,
    notify: Shared,
    notify_step: usize,
    interrupt: Option<Shared>,
    settings: Shared,
}

struct Transport {
    registers: Registers,
    ring: Ring,
    doorbell: usize,
    answer: Buffer,
}

struct Gpu {
    transport: Transport,
    request: Buffer,
}

fn registers(device: pci::Device, capability: u8) -> Option<Shared> {
    let bar = device.read(capability + 4) as u8;
    let (offset, len) = (device.read(capability + 8), device.read(capability + 12));
    let start = device.memory_64(bar).filter(|_| bar < 6 && len > 0)?.checked_add(offset.into())?;
    // SAFETY: the device says its registers are here.
    Some(unsafe { Shared::registers(start..start.checked_add(len.into())?) })
}

impl Registers {
    fn find(device: pci::Device) -> Option<Self> {
        let find = |kind: u8| {
            let mut all = device.capabilities(VENDOR_CAPABILITY);
            all.find(|&capability| device.read(capability).to_le_bytes()[3] == kind)
        };
        let notify = find(NOTIFY)?;
        Some(Self {
            common: registers(device, find(COMMON)?)?,
            notify: registers(device, notify)?,
            notify_step: device.read(notify + 16) as usize,
            interrupt: find(INTERRUPT).and_then(|capability| registers(device, capability)),
            settings: registers(device, find(SETTINGS)?)?,
        })
    }

    fn add_status(&self, bits: u8) {
        self.common.write(STATUS, self.common.read::<u8>(STATUS) | bits);
    }

    fn reset(&self) {
        self.common.write(STATUS, 0u8);
        poll(RESET_MS, || (self.common.read::<u8>(STATUS) == 0).then_some(()));
        self.add_status(NOTICED);
        self.add_status(HAS_DRIVER);
    }

    fn offered(&self, word: u32) -> u32 {
        self.common.write(FEATURE_SELECT, word);
        self.common.read(OFFERED_FEATURES)
    }

    fn accepts(&self, features: [u32; 2]) -> bool {
        for (word, features) in (0u32..).zip(features) {
            self.common.write(ACCEPT_SELECT, word);
            self.common.write(ACCEPTED_FEATURES, features);
        }
        self.add_status(FEATURES_OK);
        self.common.read::<u8>(STATUS) & FEATURES_OK != 0
    }

    fn queue(&self) -> Option<(Ring, usize)> {
        self.common.write(QUEUE, 0u16);
        let size = self.common.read::<u16>(QUEUE_SIZE).min(MOST_IN_QUEUE);
        let ring = if size >= 2 { Ring::new(size)? } else { return None };
        self.common.write(QUEUE_SIZE, size);
        for (place, address) in (QUEUE_ADDRESSES..).step_by(8).zip(ring.addresses()) {
            self.common.write(place, address);
        }
        let doorbell = usize::from(self.common.read::<u16>(QUEUE_NOTIFY)) * self.notify_step;
        self.common.write(QUEUE_ENABLE, 1u16);
        Some((ring, doorbell))
    }
}

impl Gpu {
    fn find() -> Result<(Self, bool), &'static str> {
        let device = DEVICES.into_iter().find_map(|id| pci::find(VENDOR, id));
        let device = device.ok_or("no 1af4:1050 or 1af4:1010 on the PCI bus -- none attached")?;
        device.enable_ports_and_registers();
        let registers = Registers::find(device)
            .ok_or("the device is on the bus but its modern virtio config caps could not be mapped")?;
        registers.reset();
        device.let_it_use_memory();
        match Self::start(&registers) {
            Ok((ring, doorbell, has_3d)) => {
                let buffers = (Buffer::new(REQUEST_ROOM), Buffer::new(ANSWER_ROOM));
                let (Some(request), Some(answer)) = buffers else { return Err("there is no memory for its commands") };
                Ok((Self { transport: Transport { registers, ring, doorbell, answer }, request }, has_3d))
            }
            Err(why) => {
                registers.add_status(FAILED);
                Err(why)
            }
        }
    }

    fn start(registers: &Registers) -> Result<(Ring, usize, bool), &'static str> {
        if registers.offered(1) & VERSION_1 == 0 {
            return Err("the device does not offer VIRTIO_F_VERSION_1 (legacy transport)");
        }
        let mut has_3d = registers.offered(0) & HAS_3D != 0;
        let mut is_accepted = registers.accepts([if has_3d { HAS_3D } else { 0 }, VERSION_1]);
        if !is_accepted && has_3d {
            log!("[gpu3d] the device declined VERSION_1+VIRGL together; retrying 2D-only so the display is not lost");
            has_3d = false;
            registers.reset();
            is_accepted = registers.accepts([0, VERSION_1]);
        }
        if !is_accepted {
            return Err("the device cleared FEATURES_OK even for VIRTIO_F_VERSION_1 alone");
        }
        let (ring, doorbell) = registers.queue().ok_or("the control virtqueue could not be set up")?;
        registers.add_status(READY);
        Ok((ring, doorbell, has_3d))
    }
}

impl Transport {
    /// The answer's kind, or nothing if none came. The device may then still write to the answer.
    fn run(&mut self, request: &Buffer, len: usize, answer_len: usize) -> Option<u32> {
        let parts = [Part::to_device(request, 0..len), Part::from_device(&self.answer, 0..answer_len)];
        self.ring.offer(0, &parts);
        self.registers.notify.write(self.doorbell, 0u16);
        poll(ANSWER_MS, || self.ring.finished())?;
        if let Some(interrupt) = &self.registers.interrupt {
            interrupt.read::<u8>(0);
        }
        Some(self.answer.read(0))
    }
}

struct Screen {
    size: [u32; 2],
    pixels: Buffer,
}

struct Device {
    gpu: Option<Gpu>,
    screen: Option<Screen>,
    submit: Option<Buffer>,
}

struct Facts {
    why_missing: &'static str,
    capset: Capset,
}

#[derive(Clone, Copy)]
pub struct Capset {
    pub id: u32,
    pub version: u32,
    pub bytes: u32,
}

impl Capset {
    const NONE: Self = Self { id: 0, version: 0, bytes: 0 };
}

static DEVICE: TaskLock<Device> = TaskLock::new(Device { gpu: None, screen: None, submit: None });
static FACTS: Once<Facts> = Once::new();

const SCREEN: u32 = 1;
const USUAL: [u32; 2] = [1024, 768];
const LARGEST: [u32; 2] = [1920, 1200];
const PIXEL: u32 = 4;

impl Gpu {
    fn make_screen(&mut self) -> Result<Option<Screen>, &'static str> {
        let (size, is_enabled) = self
            .display_size()
            .ok_or("GET_DISPLAY_INFO got no answer: the queue is live but the device is not replying")?;
        let size = if size.contains(&0) { USUAL } else { [size[0].min(LARGEST[0]), size[1].min(LARGEST[1])] };
        let bytes = size[0] * size[1] * PIXEL;
        let Some(pixels) = Buffer::new(bytes as usize) else {
            log!("[virtio-gpu] no 2D scanout: no room in one piece for {bytes} bytes. 3D does not need it.");
            return Ok(None);
        };
        let shown = self
            .create_2d(SCREEN, size)
            .and_then(|()| self.attach_memory(SCREEN, &[(pixels.address(), bytes)]))
            .and_then(|()| self.show_on_display(SCREEN, size));
        if shown.is_none() {
            log!(
                "[virtio-gpu] 2D scanout setup was REFUSED by the device (CREATE_2D/ATTACH_BACKING/SET_SCANOUT); 3D is \
                 unaffected."
            );
            return Ok(None);
        }
        log!(
            "[ ok ] virtio-gpu up: scanout 0 {}x{} (enabled={}), resource {SCREEN} live (boot display stays on the \
             linear framebuffer).",
            size[0],
            size[1],
            u8::from(is_enabled)
        );
        Ok(Some(Screen { size, pixels }))
    }

    /// The newer of the two known kinds is preferred.
    fn choose_capset(&mut self, has_3d: bool) -> Capset {
        const VIRGL: u32 = 1;
        const VIRGL2: u32 = 2;
        const COUNT: usize = 12;
        let mut chosen = Capset::NONE;
        if !has_3d {
            log!(
                "[gpu3d] the device did NOT offer VIRTIO_GPU_F_VIRGL -- this is a 2D-only virtio-gpu. On QEMU that \
                 means `-device virtio-vga` rather than `virtio-vga-gl`."
            );
            return chosen;
        }
        let count = self.transport.registers.settings.read::<u32>(COUNT);
        if count == 0 {
            log!(
                "[gpu3d] VIRGL was offered and accepted, but the device reports 0 capsets: the device model has 3D \
                 compiled in and its RENDERER did not come up. On QEMU that is a host-side GL failure, not a guest one."
            );
        }
        for index in 0..count {
            let Some(capset) = self.capset_info(index) else {
                log!("[gpu3d] capset {index}: the device refused GET_CAPSET_INFO");
                continue;
            };
            let Capset { id, version, bytes } = capset;
            let name = match id {
                VIRGL => "VIRGL",
                VIRGL2 => "VIRGL2",
                _ => "unknown",
            };
            log!("[gpu3d] capset {index}: id {id} ({name}), max version {version}, max size {bytes} bytes");
            if bytes > 0 && (id == VIRGL2 || id == VIRGL && chosen.id == 0) {
                chosen = capset;
            }
        }
        let Capset { id, version, bytes } = chosen;
        if bytes > 0 {
            log!(
                "[ ok ] virtio-gpu 3D IS AVAILABLE: capset {id} version {version}, {bytes} bytes of renderer \
                 capabilities to hand a GL driver."
            );
        }
        chosen
    }

    fn show(&mut self, screen: &Screen, area @ [x, y, ..]: [u32; 4]) -> [bool; 2] {
        let offset = (u64::from(y) * u64::from(screen.size[0]) + u64::from(x)) * u64::from(PIXEL);
        [self.transfer_2d(SCREEN, area, offset).is_some(), self.flush(SCREEN, area).is_some()]
    }
}

fn start() -> Result<Capset, &'static str> {
    let (mut gpu, has_3d) = Gpu::find()?;
    let screen = match gpu.make_screen() {
        Ok(screen) => screen,
        Err(why) => {
            gpu.transport.registers.add_status(FAILED);
            return Err(why);
        }
    };
    let capset = gpu.choose_capset(has_3d);
    let mut device = DEVICE.lock();
    (device.gpu, device.screen) = (Some(gpu), screen);
    Ok(capset)
}

pub fn prepare() {
    FACTS.get(|| match start() {
        Ok(capset) => Facts { why_missing: "", capset },
        Err(why_missing) => Facts { why_missing, capset: Capset::NONE },
    });
}

fn paint(screen: &Screen) -> Option<()> {
    let [width, height] = screen.size.map(|size| size as usize);
    let mut row = Vec::new();
    row.try_reserve_exact(width).ok()?;
    row.resize(width, 0);
    super::paint_bands(&mut row, [width, 1], width);
    let bytes: Vec<u8> = row.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
    (0..height).for_each(|y| screen.pixels.copy_from(y * bytes.len(), &bytes));
    Some(())
}

pub fn test() {
    let mut device = DEVICE.lock();
    let device = &mut *device;
    let Some(gpu) = &mut device.gpu else {
        let why = FACTS.done().map_or("nobody looked for it", |facts| facts.why_missing);
        return log!("[virtio-gpu] NOT AVAILABLE: {why} (linear-framebuffer display intact).\n");
    };
    let Some(screen) = &device.screen else {
        return log!(
            "[virtio-gpu] selftest: SKIPPED the 2D present cycle -- this device has no scanout resource (see above). 3D \
             availability is reported separately.\n"
        );
    };
    let [width, height] = screen.size;
    log!("[virtio-gpu] selftest: display info {width}x{height}; resource {SCREEN} created+attached+scanned-out.");
    let is_painted = paint(screen).is_some();
    let [is_sent, is_flushed] = gpu.show(screen, [0, 0, width, height]);
    let is_part_shown = gpu.show(screen, [0, 0, width / 2, height / 2]) == [true; 2];
    let [sent, flushed, part] = [is_sent, is_flushed, is_part_shown].map(|is_ok| if is_ok { "OK" } else { "FAIL" });
    log!("[virtio-gpu] selftest: TRANSFER_TO_HOST_2D={sent} RESOURCE_FLUSH={flushed} rect-present={part}");
    if is_painted && is_sent && is_flushed && is_part_shown {
        log!(
            "[ ok ] virtio-gpu present cycle complete: every command returned OK (test pattern transferred + flushed \
             to scanout 0).\n"
        );
    } else {
        log!("[virtio-gpu] PRESENT CYCLE FAILED (a command did not return OK).\n");
    }
}
