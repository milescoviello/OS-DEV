use alloc::vec::Vec;

use usb::Data;
use usb::hub::{self, Hub, PortStatus, Speed};

use super::Ehci;
use crate::log;
use crate::task::sleep_ms;
use crate::usb::{Found, Host};

fn status(host: &mut Ehci, hub: &Found, port: u8) -> Option<PortStatus> {
    let mut status = [0; 4];
    host.control(hub.target, &hub::get_port_status(port), Data::FromDevice(&mut status))?;
    Some(PortStatus(u32::from_le_bytes(status)))
}

fn reset(host: &mut Ehci, hub: &Found, port: u8) -> Option<PortStatus> {
    const STEP_MS: u64 = 10;
    const MOST_STEPS: usize = 50;
    host.control(hub.target, &hub::set_port(port, hub::RESET), Data::None)?;
    let done = (0..MOST_STEPS).find_map(|_| {
        sleep_ms(STEP_MS);
        status(host, hub, port).filter(|status| status.0 & hub::RESET_CHANGED != 0)
    })?;
    for change in hub::changes(false) {
        host.control(hub.target, &hub::clear_port(port, change), Data::None)?;
    }
    Some(done)
}

/// A device that is slower than the hub needs transfers in two halves, which this driver does not have.
pub fn find_devices(host: &mut Ehci, hub: &Found, first_address: u8) -> Option<Vec<(u8, Found)>> {
    let mut descriptor = [0; hub::DESCRIPTOR_LEN];
    hub.configure(host)?;
    host.control(hub.target, &hub::get_descriptor(false), Data::FromDevice(&mut descriptor))?;
    let facts = Hub::new(&descriptor)?;
    for port in 1..=facts.ports {
        host.control(hub.target, &hub::set_port(port, hub::POWER), Data::None)?;
    }
    sleep_ms(facts.power_ms.max(100));
    let mut devices = Vec::new();
    for port in 1..=facts.ports {
        let before = status(host, hub, port)?;
        if !before.is_connected() {
            continue;
        }
        let Some(now) = reset(host, hub, port).filter(|status| status.is_enabled()) else {
            log!("[ehci] port {port} of the hub has a device that does not start");
            continue;
        };
        if now.speed(false) != Speed::High {
            log!("[ehci] port {port} of the hub has a device of speed {:?}, which is not used", now.speed(false));
            continue;
        }
        let Some(found) = Found::read(host, first_address + devices.len() as u8) else {
            log!("[ehci] port {port} of the hub has a device that does not say what it is");
            continue;
        };
        log!("[ehci] port {port} of the hub: {found}");
        devices.try_reserve(1).ok()?;
        devices.push((port, found));
    }
    Some(devices)
}
