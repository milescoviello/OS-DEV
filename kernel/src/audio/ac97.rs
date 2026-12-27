use super::{FRAMES_PER_PAGE, PAGE, PAGES};
use crate::port::Port;
use crate::shared::Buffer;
use crate::{log, pci, timer};

const INTEL: u16 = 0x8086;
const ICH: u16 = 0x2415;
const SAMPLES_PER_PAGE: u32 = FRAMES_PER_PAGE as u32 * 2;
const ENTRY: usize = 8;
const RESET_MS: u64 = 100;

const RESET_MIXER: u16 = 0x00;
const MASTER_VOLUME: u16 = 0x02;
const SOUND_VOLUME: u16 = 0x18;
const LOUDEST: u16 = 0;

const LIST: u16 = 0x10;
const PLAYING: u16 = 0x14;
const LAST_VALID: u16 = 0x15;
const SAMPLES_LEFT: u16 = 0x18;
const CONTROL: u16 = 0x1B;
const RUNS: u8 = 1 << 0;
const RESETS: u8 = 1 << 1;

struct Ports(u16);

impl Ports {
    fn at<T>(&self, register: u16) -> Port<T> {
        // SAFETY: the ports are those of the sound card, which only this driver uses.
        unsafe { Port::new(self.0 + register) }
    }
}

pub struct Device {
    output: Ports,
    list: Buffer,
}

impl Device {
    pub fn find(pages: &Buffer) -> Option<Self> {
        let Some(card) = pci::find(INTEL, ICH) else {
            log!("[ac97] no device");
            return None;
        };
        card.enable_ports_and_registers();
        let (mixer, output) = (Ports(card.ports(0)), Ports(card.ports(1)));
        output.at::<u8>(CONTROL).write(0);
        card.let_it_use_memory();
        mixer.at::<u16>(RESET_MIXER).write(1);
        mixer.at::<u16>(MASTER_VOLUME).write(LOUDEST);
        mixer.at::<u16>(SOUND_VOLUME).write(LOUDEST);
        let list = Buffer::new(PAGES * ENTRY)?;
        if !list.is_below_4_gib() || !pages.is_below_4_gib() {
            log!("[ac97] no memory below 4 GiB");
            return None;
        }
        for page in 0..PAGES {
            list.write(page * ENTRY, (pages.address() + (page * PAGE) as u64) as u32);
            list.write(page * ENTRY + 4, SAMPLES_PER_PAGE);
        }
        log!("[ ok ] AC'97 audio: NAM={:x} NABM={:x}", mixer.0, output.0);
        Some(Self { output, list })
    }

    pub fn start(&self) {
        let control = self.output.at::<u8>(CONTROL);
        control.write(RESETS);
        timer::poll(RESET_MS, || (control.read() & RESETS == 0).then_some(()));
        self.output.at::<u32>(LIST).write(self.list.address() as u32);
        self.output.at::<u8>(LAST_VALID).write(PAGES as u8 - 1);
        control.write(RUNS);
    }

    pub fn stop(&self) {
        self.output.at::<u8>(CONTROL).write(0);
    }

    /// The card stops after the last valid page, so that has to stay one behind.
    pub fn frame_playing(&self) -> usize {
        let page = || usize::from(self.output.at::<u8>(PLAYING).read()) % PAGES;
        let (page, left) = loop {
            let (before, left) = (page(), self.output.at::<u16>(SAMPLES_LEFT).read());
            if page() == before {
                break (before, usize::from(left));
            }
        };
        self.output.at::<u8>(LAST_VALID).write(((page + PAGES - 1) % PAGES) as u8);
        page * FRAMES_PER_PAGE + FRAMES_PER_PAGE.saturating_sub(left / 2)
    }
}
