use alloc::string::String;
use alloc::vec::Vec;

use usb::Data;
use usb::request::{self, CONFIGURATION, Setup};
use usb::video::controls::{Ask, Control, Controls};
use usb::video::{Assembler, Camera, Pictures};

use super::stream::{Part, Ring};
use super::{EHCI, Ehci};
use crate::camera::{Setting, chosen};
use crate::lock::TaskLock;
use crate::log;
use crate::once::Once;
use crate::usb::{Found, Host, Target};

pub struct Facts {
    pub camera: Camera,
    pub controls: Controls,
    pub name: String,
    target: Target,
}

static FACTS: Once<Option<Facts>> = Once::new();
static RING: TaskLock<Option<Ring>> = TaskLock::new(None);

pub fn facts() -> Option<&'static Facts> {
    FACTS.done()?.as_ref()
}

fn whole_configuration(host: &mut Ehci, target: Target) -> Option<Vec<u8>> {
    const LARGEST: usize = 8192;
    let mut header = [0; 9];
    host.control(target, &request::get_descriptor(CONFIGURATION, 9), Data::FromDevice(&mut header))?;
    let len = usize::from(u16::from_le_bytes([header[2], header[3]])).clamp(header.len(), LARGEST);
    let mut whole = Vec::new();
    whole.try_reserve_exact(len).ok()?;
    whole.resize(len, 0);
    host.control(target, &request::get_descriptor(CONFIGURATION, len as u16), Data::FromDevice(&mut whole))?;
    Some(whole)
}

fn text(host: &mut Ehci, target: Target, index: u8) -> Option<String> {
    let mut bytes = [0; 128];
    if index == 0 {
        return None;
    }
    let mut start = [0; 2];
    host.control(target, &request::get_string(index, 2), Data::FromDevice(&mut start))?;
    let len = usize::from(start[0]).min(bytes.len());
    host.control(target, &request::get_string(index, len as u8), Data::FromDevice(&mut bytes[..len]))?;
    let units = bytes.get(2..len)?.as_chunks().0.iter().map(|unit| u16::from_le_bytes(*unit));
    Some(char::decode_utf16(units).map_while(Result::ok).collect())
}

fn read(host: &mut Ehci, found: &Found) -> Option<Facts> {
    const PRODUCT_NAME: usize = 15;
    let whole = whole_configuration(host, found.target)?;
    let (camera, controls) = (Camera::read(&whole)?, Controls::read(&whole)?);
    let name = text(host, found.target, found.descriptor[PRODUCT_NAME]).unwrap_or_else(|| String::from("Camera"));
    *RING.lock() = Some(Ring::new()?);
    found.configure(host)?;
    host.control(found.target, &camera.use_share(None), Data::None)?;
    Some(Facts { camera, controls, name, target: found.target })
}

pub(super) fn find(host: &mut Ehci, devices: &[(u8, Found)]) {
    let is_camera = |found: &&Found| found.interface(|[class, ..]| class == usb::video::CLASS).is_some();
    let found = devices.iter().map(|(_, found)| found).find(is_camera);
    let facts = FACTS.get(|| found.and_then(|found| read(host, found)));
    if let Some(Facts { camera, name, .. }) = facts {
        let sizes = camera.formats.iter().map(|format| format.sizes.len()).sum::<usize>();
        log!("[ ok ] [camera] {name}: {} formats, {sizes} sizes", camera.formats.len());
    }
}

pub fn ask(control: &Control, what: Ask) -> Option<i32> {
    let facts = facts()?;
    let mut bytes = [0; 4];
    let answer = Data::FromDevice(&mut bytes[..control.bytes.into()]);
    EHCI.host.lock().as_mut()?.control(facts.target, &facts.controls.ask(control, what), answer)?;
    Some(control.value(&bytes))
}

pub fn set(control: &Control, value: i32) -> Option<()> {
    let facts = facts()?;
    let bytes = control.to_bytes(value);
    let data = Data::ToDevice(&bytes[..control.bytes.into()]);
    EHCI.host.lock().as_mut()?.control(facts.target, &facts.controls.set(control), data)
}

pub struct Stream(());

impl Stream {
    pub fn start(setting: Setting) -> Option<Self> {
        let Facts { camera, target, .. } = facts()?;
        let (format, size) = chosen(setting)?;
        let mut place = EHCI.host.lock();
        let host = place.as_mut()?;
        let mut wish = camera.wish(format, size, setting.interval);
        let mut ask = |setup: &Setup, data: Data| host.control(*target, setup, data);
        ask(&camera.propose(), Data::ToDevice(wish.bytes()))?;
        ask(&camera.proposal(), Data::FromDevice(wish.bytes_mut()))?;
        ask(&camera.decide(), Data::ToDevice(wish.bytes()))?;
        let share = camera.share_for(wish.bytes_per_transfer())?;
        ask(&camera.use_share(Some(share)), Data::None)?;
        let mut ring = RING.lock();
        let is_started = ring.as_mut()?.start(host, *target, camera.endpoint, share.packet, share.packets);
        if is_started.is_none() {
            host.control(*target, &camera.use_share(None), Data::None);
        }
        is_started.map(|()| Self(()))
    }

    pub fn take(&mut self, assembler: &mut Assembler, pictures: &mut impl Pictures) {
        let host = EHCI.host.lock();
        let (Some(host), Some(ring)) = (host.as_ref(), &mut *RING.lock()) else { return };
        ring.take(host, |part| match part {
            Part::Data(payload) => assembler.take(payload, pictures),
            Part::Lost => assembler.lose(),
        });
    }

    pub fn stop(self) {
        let mut host = EHCI.host.lock();
        if let (Some(host), Some(ring), Some(facts)) = (host.as_mut(), &*RING.lock(), facts()) {
            ring.stop(host);
            host.control(facts.target, &facts.camera.use_share(None), Data::None);
        }
    }
}
