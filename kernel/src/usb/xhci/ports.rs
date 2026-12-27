use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use usb::Data;
use usb::descriptor::{DISK, Endpoint, Interface, POINTER_OR_KEYBOARD, Transfer};
use usb::hid::Layout;
use usb::hub::{self, Hub, PortStatus, Speed};
use usb::request;

use super::super::{Found, inputs};
use super::slot::{
    Handle, Place, Reader, context_of, control, learn_max_packet, leave, listen, open, read_hub, settle,
};
use super::*;
use crate::storage;
use crate::task::new::Plan;
use crate::timer::poll;

const RESETS_PORT: u32 = 1 << 4;
const HAS_RESET: u32 = 1 << 21;
const HAS_CONNECTION_CHANGED: u32 = 1 << 17;
const TRIES: usize = 3;
const DEEPEST: u8 = 5;
const STACK_SIZE: u64 = 128 * 1024;
const HAS_BOOT_REPORTS: u8 = 1;

struct Attached {
    place: Place,
    handle: Option<Handle>,
    hub: Option<Hub>,
    about: Option<About>,
    is_used: bool,
}

struct About {
    descriptors: Vec<u8>,
    maker: String,
    product: String,
    serial: String,
}

pub struct Shown {
    pub name: String,
    pub number: u8,
    pub speed: Speed,
    pub descriptors: Vec<u8>,
    pub maker: String,
    pub product: String,
    pub serial: String,
    pub ports: u8,
}

fn about(found: &Found<Handle>) -> Option<About> {
    const MAKER: usize = 14;
    const PRODUCT: usize = 15;
    let whole = &found.configuration[..found.len];
    let mut descriptors = Vec::new();
    descriptors.try_reserve_exact(found.descriptor.len() + whole.len()).ok()?;
    descriptors.extend_from_slice(&found.descriptor);
    descriptors.extend_from_slice(whole);
    let text = |index: u8| read_text(found.target, index).unwrap_or_default();
    Some(About {
        descriptors,
        maker: text(found.descriptor[MAKER]),
        product: text(found.descriptor[PRODUCT]),
        serial: text(found.serial),
    })
}

fn read_text(handle: Handle, index: u8) -> Option<String> {
    const MOST: usize = 128;
    const HEADER: usize = 2;
    if index == 0 {
        return None;
    }
    let mut text = [0; MOST];
    control(handle, &request::get_string(index, MOST as u8), Data::FromDevice(&mut text))?;
    let letters =
        text.get(HEADER..usize::from(text[0]))?.as_chunks().0.iter().map(|&letter| u16::from_le_bytes(letter));
    Some(char::decode_utf16(letters).map(|letter| letter.unwrap_or('?')).collect())
}

pub fn shown() -> Vec<Shown> {
    let devices = ATTACHED.lock();
    let shown = devices.iter().filter_map(|attached| {
        let About { descriptors, maker, product, serial } = attached.about.as_ref()?;
        Some(Shown {
            name: format!("1-{}", attached.place),
            number: number_of(attached.handle?),
            speed: attached.place.speed,
            descriptors: descriptors.clone(),
            maker: maker.clone(),
            product: product.clone(),
            serial: serial.clone(),
            ports: attached.hub.map_or(0, |hub| hub.ports),
        })
    });
    shown.collect()
}

pub struct Facts {
    pub handle: Handle,
    pub speed: Speed,
    pub is_used: bool,
    pub descriptors: Vec<u8>,
}

fn number_of(handle: Handle) -> u8 {
    handle.slot + 1
}

pub fn facts_of(number: u8) -> Option<Facts> {
    let devices = ATTACHED.lock();
    let is_it = |attached: &&Attached| attached.handle.is_some_and(|handle| number_of(handle) == number);
    let attached = devices.iter().find(is_it)?;
    let descriptors = attached.about.as_ref()?.descriptors.clone();
    Some(Facts { handle: attached.handle?, speed: attached.place.speed, is_used: attached.is_used, descriptors })
}

pub fn numbers() -> Vec<u8> {
    ATTACHED.lock().iter().filter_map(|attached| attached.about.as_ref().and(attached.handle)).map(number_of).collect()
}

static ATTACHED: TaskLock<Vec<Attached>> = TaskLock::new(Vec::new());

impl fmt::Display for Place {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        write!(out, "{}", self.port + 1)?;
        (0..self.depth).try_for_each(|depth| write!(out, ".{}", self.way >> (depth * 4) & 15))
    }
}

impl Place {
    fn behind(&self, hub: Handle, port: u8, speed: Speed) -> Self {
        let translator = match (self.speed, speed) {
            (Speed::High, Speed::Full | Speed::Low) => Some((hub.slot, port)),
            _ => self.translator,
        };
        let way = self.way | u32::from(port.min(15)) << (self.depth * 4);
        Self { port: self.port, way, depth: self.depth + 1, speed, translator }
    }

    fn is_at_or_behind(&self, other: &Self) -> bool {
        let mask = (1 << (u32::from(other.depth) * 4)) - 1;
        self.port == other.port && self.depth >= other.depth && self.way & mask == other.way
    }
}

fn reset_port(index: usize) -> Option<Place> {
    with(|host| host.change_port(index, RESETS_PORT))?;
    poll(500, || with(|host| host.port(index) & HAS_RESET != 0)?.then_some(()));
    with(|host| host.change_port(index, host.port(index) & CHANGES & !HAS_CONNECTION_CHANGED));
    settle();
    let state = with(|host| host.port(index))?;
    let speed = match state >> 10 & 0x0F {
        1 => Speed::Full,
        2 => Speed::Low,
        3 => Speed::High,
        _ => Speed::Super,
    };
    let is_ready = state & (IS_CONNECTED | IS_ENABLED) == IS_CONNECTED | IS_ENABLED;
    is_ready.then_some(Place { port: index, way: 0, depth: 0, speed, translator: None })
}

fn read_device(place: Place) -> Option<Found<Handle>> {
    const MOST_BYTES: usize = 1024;
    let handle = place.attach()?;
    settle();
    let found = learn_max_packet(handle)
        .and_then(|_| Found::read_from(handle, MOST_BYTES, |setup, data| control(handle, setup, data)));
    if found.is_none() {
        leave(handle);
    }
    found
}

fn use_as_hub(place: Place, found: &Found<Handle>) -> Option<Hub> {
    let handle = found.target;
    let has_usb_3 = place.speed == Speed::Super;
    let interface = found.interface(|class| class[0] == hub::CLASS)?;
    let endpoint = interface.endpoint(Transfer::Interrupt, true)?;
    let hub = read_hub(handle, has_usb_3)?;
    if has_usb_3 {
        control(handle, &hub::set_depth(place.depth), Data::None)?;
    }
    open(handle, &[(endpoint, Transfer::Interrupt, Some(Reader::Hub))], Some(hub))?;
    for port in 1..=hub.ports {
        control(handle, &hub::set_port(port, hub::POWER), Data::None);
    }
    listen(handle, &endpoint)?;
    Some(hub)
}

fn open_input(handle: Handle, interface: &Interface, endpoint: &Endpoint) -> Option<&'static str> {
    let mut description = Vec::new();
    let len = interface.len_of_report_layout()?;
    description.try_reserve_exact(len.into()).ok()?;
    description.resize(len.into(), 0);
    control(handle, &request::get_report_layout(interface.number, len), Data::FromDevice(&mut description))?;
    let layout = Layout::new(&description)?;
    if interface.class[1] == HAS_BOOT_REPORTS {
        control(handle, &request::set_protocol(interface.number, request::OWN_PROTOCOL), Data::None);
    }
    control(handle, &request::report_only_changes(interface.number), Data::None);
    inputs::open((handle.slot, context_of(endpoint)), layout)
}

fn use_inputs(place: Place, found: &Found<Handle>) -> usize {
    let mut count = 0;
    for interface in found.interfaces().filter(|own| own.class[0] == POINTER_OR_KEYBOARD && own.alternative == 0) {
        let Some(endpoint) = interface.endpoint(Transfer::Interrupt, true) else { continue };
        let Some(name) = open_input(found.target, &interface, &endpoint) else { continue };
        let is_open = open(found.target, &[(endpoint, Transfer::Interrupt, Some(Reader::Input))], None)
            .and_then(|()| listen(found.target, &endpoint));
        if is_open.is_some() {
            count += 1;
            log!("[xhci] port {place}: {found} is a {name}");
        }
    }
    count
}

/// Returns nothing when the device does not answer, so that it can be asked again.
fn use_device(place: Place) -> Option<Attached> {
    let found = read_device(place)?;
    let handle = found.target;
    control(handle, &request::set_configuration(found.configuration()?.value()), Data::None)?;
    let mut attached = Attached { place, handle: Some(handle), hub: None, about: about(&found), is_used: true };
    if found.class == hub::CLASS && place.depth < DEEPEST {
        attached.hub = use_as_hub(place, &found);
        match attached.hub {
            Some(hub) => log!("[xhci] port {place}: {found} is a hub with {} ports", hub.ports),
            None => log!("[xhci] port {place}: {found} is a hub that does not work"),
        }
    } else if let Some(interface) = found.interface(|class| class == DISK) {
        if disks::add(place, &found, &interface).is_none() {
            log!("[xhci] port {place}: {found} is a disk that does not work, or one too many");
        }
    } else if use_inputs(place, &found) == 0 {
        attached.is_used = false;
        log!("[xhci] port {place}: {found} is no disk, keyboard, mouse or hub");
    }
    Some(attached)
}

fn attach(devices: &mut Vec<Attached>, find: impl Fn() -> Option<Place>) {
    let mut last = None;
    for _ in 0..TRIES {
        let Some(place) = find() else { break };
        last = Some(place);
        if let Some(attached) = use_device(place) {
            devices.push(attached);
            return look_at_hub(devices, devices.len() - 1);
        }
    }
    if let Some(place) = last {
        log!("[xhci] port {place}: a device does not answer");
        devices.push(Attached { place, handle: None, hub: None, about: None, is_used: false });
    }
}

fn detach(devices: &mut Vec<Attached>, place: Place) {
    devices.retain(|attached| {
        let is_gone = attached.place.is_at_or_behind(&place);
        if is_gone {
            log!("[xhci] port {}: the device is gone", attached.place);
        }
        if is_gone && let Some(handle) = attached.handle {
            inputs::close(handle.slot);
            disks::remove(handle);
            leave(handle);
            programs::lose(handle.slot);
        }
        !is_gone
    });
}

fn look_at_ports(devices: &mut Vec<Attached>) {
    let count = with(|host| host.ports).unwrap_or(0);
    for index in 0..count {
        let Some(state) = with(|host| {
            let state = host.port(index);
            host.change_port(index, state & CHANGES);
            state
        }) else {
            return;
        };
        let known = devices.iter().find(|attached| attached.place.port == index && attached.place.depth == 0);
        let known = known.map(|attached| attached.place);
        if let Some(place) = known
            && (state & IS_CONNECTED == 0 || state & HAS_CONNECTION_CHANGED != 0)
        {
            detach(devices, place);
        }
        if state & IS_CONNECTED != 0 && (known.is_none() || state & HAS_CONNECTION_CHANGED != 0) {
            attach(devices, || reset_port(index));
        }
    }
}

fn port_status(hub: Handle, port: u8) -> Option<PortStatus> {
    let mut status = [0; 4];
    control(hub, &hub::get_port_status(port), Data::FromDevice(&mut status))?;
    Some(PortStatus(u32::from_le_bytes(status)))
}

fn reset_port_of_hub(own: Place, hub: Handle, port: u8) -> Option<Place> {
    const MOST_MS: u64 = 500;
    const STEP_MS: u64 = 10;
    let has_usb_3 = own.speed == Speed::Super;
    control(hub, &hub::set_port(port, hub::RESET), Data::None)?;
    let has_reset = (0..MOST_MS / STEP_MS).any(|_| {
        sleep_ms(STEP_MS);
        port_status(hub, port).is_some_and(|status| status.0 & hub::RESET_CHANGED != 0)
    });
    hub::changes(has_usb_3).for_each(|change| {
        control(hub, &hub::clear_port(port, change), Data::None);
    });
    settle();
    let status = port_status(hub, port).filter(|status| has_reset && status.is_connected() && status.is_enabled())?;
    Some(own.behind(hub, port, status.speed(has_usb_3)))
}

fn look_at_hub(devices: &mut Vec<Attached>, index: usize) {
    let Some(&Attached { place, handle: Some(handle), hub: Some(hub), .. }) = devices.get(index) else { return };
    sleep_ms(hub.power_ms.max(100));
    for port in 1..=hub.ports {
        let Some(status) = port_status(handle, port) else { return };
        hub::changes(place.speed == Speed::Super).filter(|change| status.0 & 1 << change != 0).for_each(|change| {
            control(handle, &hub::clear_port(port, change), Data::None);
        });
        let here = place.behind(handle, port, Speed::High);
        let is_here = |other: &Place| other.depth == here.depth && other.is_at_or_behind(&here);
        let known = devices.iter().map(|attached| attached.place).find(is_here);
        if let Some(known) = known
            && (!status.is_connected() || status.has_connection_changed())
        {
            detach(devices, known);
        }
        if status.is_connected() && (known.is_none() || status.has_connection_changed()) {
            attach(devices, || reset_port_of_hub(place, handle, port));
        }
    }
}

fn look_at_changed_hubs(devices: &mut Vec<Attached>, changed: u64) {
    let is_changed = |handle: &Handle| changed & 1 << (handle.slot % 64) != 0;
    let hubs: Vec<Place> = devices
        .iter()
        .filter(|attached| attached.hub.is_some() && attached.handle.as_ref().is_some_and(is_changed))
        .map(|attached| attached.place)
        .collect();
    for hub in hubs {
        if let Some(index) = devices.iter().position(|attached| attached.place == hub) {
            look_at_hub(devices, index);
        }
    }
}

/// A plug makes and loses contact for a moment, so this waits until that is over.
fn serve() {
    const SETTLES_MS: u64 = 100;
    const LOOK_AGAIN_MS: u64 = 1000;
    const WITHOUT_INTERRUPTS_MS: u64 = 100;
    loop {
        let Some((has_interrupts, has_any)) = with(|host| {
            let has_any = host.has_changed_ports || host.changed_hubs != 0;
            if has_any {
                host.waiting_for_ports.leave()
            } else {
                host.waiting_for_ports.join()
            }
            (host.has_interrupts, has_any)
        }) else {
            return;
        };
        if !has_any {
            task::sleep_until_woken(if has_interrupts { LOOK_AGAIN_MS } else { WITHOUT_INTERRUPTS_MS });
            continue;
        }
        sleep_ms(SETTLES_MS);
        let mut devices = ATTACHED.lock();
        let changes =
            with(|host| (core::mem::take(&mut host.has_changed_ports), core::mem::take(&mut host.changed_hubs)));
        let Some((has_changed_ports, changed_hubs)) = changes else { return };
        if has_changed_ports {
            look_at_ports(&mut devices);
        }
        look_at_changed_hubs(&mut devices, changed_hubs);
        storage::find_new();
    }
}

pub fn start() -> Option<()> {
    let (mut host, device) = Xhci::find()?;
    host.turn_on_interrupts(device);
    *HOST.lock() = Some(host);
    let commands = Commands { input: Buffer::new(PAGE as usize)? };
    let answers = commands.run(Kind::Nothing, 0, 0).is_some();
    *COMMANDS.lock() = Some(commands);
    if !answers {
        *HOST.lock() = None;
        log!("[xhci] the controller does not answer");
        return None;
    }
    with(|host| (host.has_changed_ports, host.changed_hubs) = (false, 0));
    look_at_ports(&mut ATTACHED.lock());
    // Each hub in a row of them is looked at from inside the one before it.
    task::new::spawn(serve, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL }).then_some(())
}

pub fn self_test(can_write: bool) {
    let Some((version, slots, ports)) = with(|host| (host.version, host.most_slots, host.ports)) else {
        return log!(
            "[xhci] no xHCI (USB 3.0) controller found (none attached; UHCI + EHCI + their devices intact).\n"
        );
    };
    let [minor, major] = version.to_le_bytes();
    log!("[ ok ] xHCI HC up: USB 3.0 host, HCIVERSION={major:x}.{minor:02x}, MaxSlots={slots} MaxPorts={ports}");
    if ATTACHED.lock().is_empty() {
        return log!("[xhci] command + event rings up but no device on any root port\n");
    }
    for disk in 0..MOST_DISKS {
        disks::check(disk, can_write);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usb::xhci::slot::test_handle;

    #[test]
    fn a_place_says_which_hubs_lead_to_it() {
        let root = Place { port: 3, way: 0, depth: 0, speed: Speed::High, translator: None };
        let hub = root.behind(test_handle(5), 2, Speed::High);
        let mouse = hub.behind(test_handle(6), 4, Speed::Low);
        assert_eq!((hub.way, hub.translator), (0x2, None));
        assert_eq!((mouse.way, mouse.depth, mouse.translator), (0x42, 2, Some((6, 4))));
        assert_eq!(format!("{root} {hub} {mouse}"), "4 4.2 4.2.4");
        assert!(mouse.is_at_or_behind(&hub) && mouse.is_at_or_behind(&root) && hub.is_at_or_behind(&hub));
        assert!(!hub.is_at_or_behind(&mouse));
        let other = root.behind(test_handle(5), 3, Speed::High);
        assert!(!mouse.is_at_or_behind(&other) && !other.is_at_or_behind(&hub));
    }
}
