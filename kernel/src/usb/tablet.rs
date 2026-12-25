use core::ffi::c_int;

use capi::export;
use usb::descriptor::{BOOT_KEYBOARD, POINTER_OR_KEYBOARD, Transfer};

use super::uhci::{Reports, first_device};
use super::{Found, UHCI};
use crate::input::mouse;
use crate::lock::TaskLock;
use crate::log;

const LARGEST_PLACE: i32 = 32767;
const SHORTEST: usize = 5;

static TABLET: TaskLock<Option<Reports>> = TaskLock::new(None);

fn open(found: &Found) -> Option<Reports> {
    let interface = found.interface(|class| class[0] == POINTER_OR_KEYBOARD && class != BOOT_KEYBOARD)?;
    let endpoint = interface.endpoint(Transfer::Interrupt, true)?;
    let mut host = UHCI.host.lock();
    let host = host.as_mut()?;
    found.configure(host)?;
    log!("[usb] tablet ready: ep{} maxp={} (absolute pointer)", endpoint.number, endpoint.max_packet);
    host.reports(found.target, endpoint)
}

fn follow(report: [u8; 8], len: usize) {
    if len < SHORTEST {
        return;
    }
    let [buttons, x_low, x_high, y_low, y_high, wheel, ..] = report;
    let place = |low, high, size: i32| i32::from(u16::from_le_bytes([low, high])) * (size - 1) / LARGEST_PLACE;
    let (width, height) = mouse::screen();
    mouse::put_at(place(x_low, x_high, width), place(y_low, y_high, height), (buttons & 7).into());
    if len > SHORTEST {
        mouse::turn_wheel(wheel.cast_signed().into());
    }
}

export! {
    fn usb_tablet_init() -> c_int {
        let tablet = first_device(open);
        if tablet.is_none() {
            log!("[usb] no USB tablet");
            return -1;
        }
        let (width, height) = mouse::screen();
        mouse::put_at(width / 2, height / 2, 0);
        *TABLET.lock() = tablet;
        0
    }
    fn usb_tablet_poll() {
        let report = TABLET.lock().as_mut().and_then(Reports::next);
        if let Some((report, len)) = report {
            follow(report, len);
        }
    }
}
