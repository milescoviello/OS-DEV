use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering::*};

use usb::hid::{Layout, Place, State};

use super::keyboard::Keys;
use super::xhci::LARGEST_REPORT;
use crate::input::{self, mouse};
use crate::lock::Lock;
use crate::timer;

const MOST_INPUTS: usize = 16;
const MOST_WAITING: usize = 32;
const REPEATS_AFTER_MS: u64 = 400;
const REPEATS_EVERY_MS: u64 = 33;

type SlotAndContext = (u8, usize);

struct Input {
    from: SlotAndContext,
    layout: Layout,
    keys: Keys,
}

struct Report {
    from: SlotAndContext,
    bytes: [u8; LARGEST_REPORT],
    len: usize,
}

static INPUTS: Lock<Vec<Input>> = Lock::new(Vec::new());
static REPORTS: Lock<Vec<Report>> = Lock::new(Vec::new());
static REPEATED: Lock<Option<Repeated>> = Lock::new(None);
static REPEATS_AT: AtomicU64 = AtomicU64::new(u64::MAX);

struct Repeated {
    from: SlotAndContext,
    usage: u8,
    character: u8,
}

pub fn open(from: SlotAndContext, layout: Layout) -> Option<&'static str> {
    let name = match (layout.has_keys(), layout.has_pointer()) {
        (true, true) => "keyboard and mouse",
        (true, false) => "keyboard",
        (false, true) => "mouse",
        (false, false) => "device with media keys",
    };
    let mut inputs = INPUTS.lock();
    if inputs.len() == MOST_INPUTS || inputs.try_reserve(1).is_err() {
        return None;
    }
    REPORTS.lock().try_reserve(MOST_WAITING).ok()?;
    inputs.push(Input { from, layout, keys: Keys::default() });
    Some(name)
}

pub fn close(slot: u8) {
    INPUTS.lock().retain_mut(|input| {
        let is_its = input.from.0 == slot;
        if is_its {
            input.keys.change([0; 8], input::push_event, |_, _| {});
        }
        !is_its
    });
    REPEATS_AT.store(u64::MAX, Relaxed);
}

/// The controller is locked here, so the report is only kept.
pub fn receive(from: SlotAndContext, report: &[u8]) {
    let mut reports = REPORTS.lock();
    if reports.len() < reports.capacity() {
        let mut bytes = [0; LARGEST_REPORT];
        bytes[..report.len()].copy_from_slice(report);
        reports.push(Report { from, bytes, len: report.len() });
    }
}

fn move_pointer(state: &State) {
    let is_down = |buttons: u8| i32::from(buttons & 7);
    match (state.x, state.y) {
        (Some(Place::By(right)), Some(Place::By(down))) => mouse::move_by(right, down, state.buttons.map(is_down)),
        (Some(Place::At { place: x, most: most_x }), Some(Place::At { place: y, most: most_y })) => {
            let (width, height) = mouse::screen();
            let scale =
                |place: i32, most: i32, size: i32| (i64::from(place) * i64::from(size - 1) / i64::from(most)) as i32;
            mouse::put_at(scale(x, most_x, width), scale(y, most_y, height), state.buttons.map_or(0, is_down));
        }
        _ => {
            if let Some(buttons) = state.buttons {
                mouse::move_by(0, 0, Some(is_down(buttons)));
            }
        }
    }
    if state.wheel != 0 {
        mouse::turn_wheel(state.wheel);
    }
}

impl Input {
    fn press(&mut self, state: &State) {
        let Some(keys) = state.keys else { return };
        let [a, b, c, d, e, f] = keys.pressed;
        let mut last = None;
        self.keys.change([keys.modifiers, 0, a, b, c, d, e, f], input::push_event, |usage, character| {
            input::push_from_keyboard(character);
            last = Some((usage, character));
        });
        let mut repeated = REPEATED.lock();
        if let Some((usage, character)) = last {
            *repeated = Some(Repeated { from: self.from, usage, character });
            REPEATS_AT.store(timer::ms() + REPEATS_AFTER_MS, Relaxed);
        } else if repeated.as_ref().is_some_and(|own| own.from == self.from && !keys.pressed.contains(&own.usage)) {
            REPEATS_AT.store(u64::MAX, Relaxed);
        }
    }
}

pub fn use_reports() {
    loop {
        let report = {
            let mut reports = REPORTS.lock();
            if reports.is_empty() {
                return;
            }
            reports.remove(0)
        };
        let mut inputs = INPUTS.lock();
        let Some(input) = inputs.iter_mut().find(|input| input.from == report.from) else { continue };
        let state = input.layout.read(&report.bytes[..report.len]);
        input.press(&state);
        drop(inputs);
        move_pointer(&state);
    }
}

/// A PS/2 keyboard repeats a key that is held by itself, and one with USB leaves that to the system.
pub fn repeat() {
    let now = timer::ms();
    if now < REPEATS_AT.load(Relaxed) {
        return;
    }
    REPEATS_AT.store(now + REPEATS_EVERY_MS, Relaxed);
    if let Some(repeated) = REPEATED.lock().as_ref() {
        input::push_from_keyboard(repeated.character);
    }
}
