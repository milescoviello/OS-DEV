pub mod key;
mod keyboard;
mod mouse;

use core::ffi::{c_char, c_int, c_ushort};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use capi::export;

use crate::lock::Lock;
use crate::log;

const MOST_WAITING: usize = 255;
const MOST_REPORTS: u64 = 4;

struct Waiting<T> {
    items: [T; MOST_WAITING],
    first: usize,
    len: usize,
}

impl<T: Copy> Waiting<T> {
    const fn new(empty: T) -> Self {
        Self { items: [empty; MOST_WAITING], first: 0, len: 0 }
    }

    fn put(&mut self, item: T) -> bool {
        let has_room = self.len < MOST_WAITING;
        if has_room {
            self.items[(self.first + self.len) % MOST_WAITING] = item;
            self.len += 1;
        }
        has_room
    }

    fn take(&mut self) -> Option<T> {
        self.len = self.len.checked_sub(1)?;
        let item = self.items[self.first];
        self.first = (self.first + 1) % MOST_WAITING;
        Some(item)
    }
}

static CHARACTERS: Lock<Waiting<u8>> = Lock::new(Waiting::new(0));
static EVENTS: Lock<Waiting<u16>> = Lock::new(Waiting::new(0));

#[unsafe(export_name = "g_in_pushed")]
static PUSHED: AtomicU64 = AtomicU64::new(0);
#[unsafe(export_name = "g_in_dropped")]
static DROPPED: AtomicU64 = AtomicU64::new(0);

pub fn push(character: u8) {
    let pushed = PUSHED.fetch_add(1, Relaxed) + 1;
    let has_room = CHARACTERS.lock().put(character);
    if has_room {
        return;
    }
    let dropped = DROPPED.fetch_add(1, Relaxed) + 1;
    if dropped <= MOST_REPORTS {
        log!("[kbd] ** the input ring is FULL: dropped a keystroke ({pushed} pushed, {dropped} dropped) **");
    }
}

fn push_event(event: u16) {
    EVENTS.lock().put(event);
}

export! {
    fn input_push(character: c_char) { push(character.cast_unsigned()) }
    fn input_trygetchar() -> c_int { CHARACTERS.lock().take().map_or(-1, c_int::from) }
    fn input_push_raw(event: c_ushort) { push_event(event) }
    fn input_pop_raw() -> c_int { EVENTS.lock().take().map_or(-1, c_int::from) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_comes_out_in_order_and_the_newest_is_dropped() {
        let mut waiting = Waiting::new(0);
        for round in 0..3 {
            assert_eq!((0..300).filter(|&item| waiting.put(item + round)).count(), MOST_WAITING);
            assert!((0..MOST_WAITING).all(|item| waiting.take() == Some(item + round)));
            assert_eq!(waiting.take(), None);
        }
    }
}
