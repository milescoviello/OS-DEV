use core::ffi::c_int;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::get;
use crate::processes::Process;
use crate::timer::Deadline;
use crate::{log, task};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Again {
    Soon,
    At(Deadline),
    WhenWoken,
}

pub struct Interrupted;

/// Changes that nothing told of. Each is a missing wake-up somewhere.
static MISSED: AtomicU64 = AtomicU64::new(0);

const LONGEST_MS: u64 = 1000;

impl Again {
    pub fn next_look(self, looks: u32) -> Deadline {
        const OFTEN_AT_FIRST: u32 = 512;
        match self {
            Self::Soon => Deadline::after_ms(if looks < OFTEN_AT_FIRST { 1 } else { 5 }),
            Self::At(time) => time,
            Self::WhenWoken => Deadline::after_ms(LONGEST_MS),
        }
    }
}

fn report_missed(waited_for: &dyn Fn()) {
    if MISSED.fetch_add(1, Relaxed) < 4 {
        log!("[poll] tid {} found something ready that nobody told of:", task::id());
        waited_for();
    }
}

pub fn look_until<T>(
    end: Option<Deadline>,
    is_interrupted: impl Fn() -> bool,
    hear: impl Fn(bool) -> Again,
    mut look: impl FnMut() -> Option<T>,
    report: impl Fn(),
) -> Result<Option<T>, Interrupted> {
    if let Some(found) = look() {
        return Ok(Some(found));
    }
    let mut looks = 0;
    let mut slept_through = false;
    let result = loop {
        // Before the look, or a change between the look and the sleep would be lost.
        let again = hear(true);
        if let Some(found) = look() {
            if slept_through {
                report_missed(&report);
            }
            break Ok(Some(found));
        }
        if end.is_some_and(Deadline::is_over) {
            break Ok(None);
        }
        if is_interrupted() {
            break Err(Interrupted);
        }
        let next = again.next_look(looks);
        task::sleep_until(end.map_or(next, |end| end.min(next)));
        slept_through = again == Again::WhenWoken && next.is_over();
        looks += 1;
    };
    hear(false);
    result
}

pub fn hear(process: Process, number: c_int, wanted: u32, joins: bool) -> Again {
    get(process, number).map_or(Again::WhenWoken, |open| open.kind.file().hear(wanted, joins))
}
