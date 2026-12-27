use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};

use usb::video::controls::Control;
use usb::video::{Assembler, Camera, Format, INTERVALS_PER_SECOND, Pictures, Size};

use crate::lock::{Lock, TaskLock};
use crate::log;
use crate::memory_files::{File, Shared};
use crate::task::{self, new::Plan};
use crate::timer;
use crate::usb::ehci::camera::{self as wire, Stream};
pub use crate::usb::ehci::camera::{ask, set};

const MOST_BUFFERS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    IsBusy,
    Wrong,
    NoMemory,
    Failed,
    TryAgain,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub format: usize,
    pub size: usize,
    pub interval: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Mine,
    Queued,
    Done,
}

#[derive(Clone, Copy)]
pub struct Picture {
    pub stage: Stage,
    pub len: u64,
    pub sequence: u32,
    pub ns: u64,
}

struct Place {
    file: Shared,
    picture: Picture,
}

struct Session {
    owner: u64,
    setting: Setting,
    room: u64,
    places: Vec<Place>,
    queued: VecDeque<usize>,
    done: VecDeque<usize>,
    open: Option<(usize, u64)>,
    has_to_fit: bool,
    is_streaming: bool,
    sequence: u32,
    damaged: u32,
    skipped: u32,
}

pub struct Handle(u64);

static SESSION: Lock<Session> = Lock::new(Session {
    owner: 0,
    setting: Setting { format: 0, size: 0, interval: 0 },
    room: 0,
    places: Vec::new(),
    queued: VecDeque::new(),
    done: VecDeque::new(),
    open: None,
    has_to_fit: false,
    is_streaming: false,
    sequence: 0,
    damaged: 0,
    skipped: 0,
});
static STREAM: TaskLock<Option<Stream>> = TaskLock::new(None);
static IS_RUNNING: AtomicBool = AtomicBool::new(false);

pub fn is_there() -> bool {
    wire::facts().is_some()
}

pub fn facts() -> Option<&'static Camera> {
    wire::facts().map(|facts| &facts.camera)
}

pub fn controls() -> &'static [Control] {
    wire::facts().map_or(&[], |facts| &facts.controls.all)
}

pub fn name() -> &'static str {
    wire::facts().map_or("", |facts| facts.name.as_str())
}

pub fn chosen(setting: Setting) -> Option<(&'static Format, &'static Size)> {
    let format = facts()?.formats.get(setting.format)?;
    Some((format, format.sizes.get(setting.size)?))
}

pub fn usual_setting() -> Setting {
    let sizes = facts().and_then(|camera| camera.formats.first()).map(|format| &format.sizes);
    Setting { format: 0, size: 0, interval: sizes.map_or(INTERVALS_PER_SECOND, |sizes| sizes[0].usual_interval) }
}

/// An unknown format becomes the first one, as Linux does it.
pub fn nearest(name: [u8; 4], width: u32, height: u32) -> Option<Setting> {
    let formats = &facts()?.formats;
    let format = formats.iter().position(|format| format.name == name).unwrap_or(0);
    let distance =
        |size: &Size| u32::from(size.width).abs_diff(width).saturating_add(u32::from(size.height).abs_diff(height));
    let sizes = formats[format].sizes.iter().enumerate();
    let (size, found) = sizes.min_by_key(|(_, size)| distance(size))?;
    Some(Setting { format, size, interval: found.usual_interval })
}

impl Session {
    fn forget_pictures(&mut self) {
        self.queued.clear();
        self.done.clear();
        self.open = None;
        self.places.iter_mut().for_each(|place| place.picture.stage = Stage::Mine);
    }

    fn check(&self, handle: &Handle) -> Result<(), Refused> {
        if self.owner == 0 || self.owner == handle.0 { Ok(()) } else { Err(Refused::IsBusy) }
    }
}

struct Album;

impl Pictures for Album {
    fn add(&mut self, data: &[u8]) {
        let target = {
            let mut session = SESSION.lock();
            if session.open.is_none() {
                session.open = session.queued.pop_front().map(|index| (index, 0));
            }
            let room = session.room;
            session.open.as_mut().map(|(index, len)| {
                let start = *len;
                *len += data.len() as u64;
                (*index, start, *len <= room)
            })
        };
        if let Some((index, start, true)) = target {
            let file = SESSION.lock().places.get(index).map(|place| place.file.clone());
            file.and_then(|file| file.file().write(start, data));
        }
    }

    fn finish(&mut self, is_whole: bool) {
        let mut session = SESSION.lock();
        session.sequence = session.sequence.wrapping_add(1);
        let Some((index, len)) = session.open.take() else {
            session.skipped += 1;
            return;
        };
        let fits = if session.has_to_fit { len == session.room } else { len <= session.room };
        if !is_whole || !fits {
            session.damaged += 1;
            session.queued.push_front(index);
            return;
        }
        let picture = Picture { stage: Stage::Done, len, sequence: session.sequence, ns: timer::ns() };
        if let Some(place) = session.places.get_mut(index) {
            place.picture = picture;
            session.done.push_back(index);
        }
    }
}

fn run() {
    const LOOK_AGAIN_MS: u64 = 5;
    let mut assembler = Assembler::default();
    while SESSION.lock().is_streaming {
        if let Some(stream) = STREAM.lock().as_mut() {
            stream.take(&mut assembler, &mut Album);
        }
        task::sleep_ms(LOOK_AGAIN_MS);
    }
    if let Some(stream) = STREAM.lock().take() {
        stream.stop();
    }
    let (all, damaged, skipped) = {
        let session = SESSION.lock();
        (session.sequence, session.damaged, session.skipped)
    };
    log!("[camera] sent {all} pictures: {damaged} came damaged, and {skipped} found no buffer");
    IS_RUNNING.store(false, Release);
}

impl Handle {
    pub fn open() -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        is_there().then_some(())?;
        let mut session = SESSION.lock();
        if session.setting.interval == 0 {
            session.setting = usual_setting();
        }
        Some(Self(NEXT.fetch_add(1, Relaxed)))
    }

    pub fn setting(&self) -> Setting {
        SESSION.lock().setting
    }

    pub fn choose(&self, setting: Setting) -> Result<(), Refused> {
        let mut session = SESSION.lock();
        session.check(self)?;
        if !session.places.is_empty() {
            return Err(Refused::IsBusy);
        }
        session.setting = setting;
        Ok(())
    }

    pub fn choose_interval(&self, wanted: u32) -> Result<u32, Refused> {
        let mut session = SESSION.lock();
        session.check(self)?;
        if session.is_streaming {
            return Err(Refused::IsBusy);
        }
        let (_, size) = chosen(session.setting).ok_or(Refused::Failed)?;
        session.setting.interval = size.interval_near(wanted);
        Ok(session.setting.interval)
    }

    pub fn ask_for_buffers(&self, count: usize) -> Result<usize, Refused> {
        let setting = {
            let session = SESSION.lock();
            session.check(self)?;
            if session.is_streaming {
                return Err(Refused::IsBusy);
            }
            session.setting
        };
        let (format, size) = chosen(setting).ok_or(Refused::Failed)?;
        let (room, count) = (u64::from(size.most_bytes), count.min(MOST_BUFFERS));
        let mut places = Vec::new();
        places.try_reserve_exact(count).map_err(|_| Refused::NoMemory)?;
        for _ in 0..count {
            let Some(file) = File::new(b"camera").map(Shared::from_owned) else { break };
            if file.file().resize(room).is_none() {
                break;
            }
            places.push(Place { file, picture: Picture { stage: Stage::Mine, len: 0, sequence: 0, ns: 0 } });
        }
        if places.is_empty() && count > 0 {
            return Err(Refused::NoMemory);
        }
        let count = places.len();
        let before = {
            let mut session = SESSION.lock();
            session.check(self)?;
            session.forget_pictures();
            (session.room, session.has_to_fit) = (room, !format.is_compressed());
            session.owner = if count > 0 { self.0 } else { 0 };
            core::mem::replace(&mut session.places, places)
        };
        drop(before);
        Ok(count)
    }

    pub fn picture(&self, index: usize) -> Option<(Picture, u64)> {
        let session = SESSION.lock();
        Some((session.places.get(index)?.picture, session.room))
    }

    pub fn file(&self, index: usize) -> Option<Shared> {
        SESSION.lock().places.get(index).map(|place| place.file.clone())
    }

    pub fn queue(&self, index: usize) -> Result<(), Refused> {
        let mut session = SESSION.lock();
        session.check(self)?;
        let place = session.places.get_mut(index).ok_or(Refused::Wrong)?;
        if place.picture.stage != Stage::Mine {
            return Err(Refused::Wrong);
        }
        place.picture.stage = Stage::Queued;
        session.queued.try_reserve(MOST_BUFFERS).map_err(|_| Refused::NoMemory)?;
        session.queued.push_back(index);
        Ok(())
    }

    pub fn take(&self) -> Result<usize, Refused> {
        let mut session = SESSION.lock();
        session.check(self)?;
        if !session.is_streaming {
            return Err(Refused::Wrong);
        }
        let index = session.done.pop_front().ok_or(Refused::TryAgain)?;
        session.places[index].picture.stage = Stage::Mine;
        Ok(index)
    }

    pub fn has_picture(&self) -> bool {
        let session = SESSION.lock();
        session.owner == self.0 && !session.done.is_empty()
    }

    pub fn start(&self) -> Result<(), Refused> {
        let setting = {
            let mut session = SESSION.lock();
            session.check(self)?;
            if session.places.is_empty() {
                return Err(Refused::Wrong);
            }
            if session.is_streaming {
                return Ok(());
            }
            session.done.try_reserve(MOST_BUFFERS).map_err(|_| Refused::NoMemory)?;
            (session.sequence, session.damaged, session.skipped) = (0, 0, 0);
            session.setting
        };
        wait_until_stopped();
        let stream = Stream::start(setting).ok_or(Refused::Failed)?;
        *STREAM.lock() = Some(stream);
        SESSION.lock().is_streaming = true;
        IS_RUNNING.store(true, Release);
        if !task::new::spawn(run, Plan::KERNEL) {
            IS_RUNNING.store(false, Release);
            self.stop()?;
            return Err(Refused::NoMemory);
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<(), Refused> {
        {
            let mut session = SESSION.lock();
            session.check(self)?;
            session.is_streaming = false;
        }
        wait_until_stopped();
        SESSION.lock().forget_pictures();
        Ok(())
    }
}

fn wait_until_stopped() {
    const LONGEST_MS: u64 = 1000;
    let end = timer::ms() + LONGEST_MS;
    while IS_RUNNING.load(Acquire) && timer::ms() < end {
        task::sleep_ms(1);
    }
    if IS_RUNNING.load(Acquire) {
        log!("[camera] the task that reads from the camera does not stop");
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if SESSION.lock().owner == self.0 {
            _ = self.stop();
            _ = self.ask_for_buffers(0);
        }
    }
}
