mod controller;
pub mod key;
pub mod keyboard;
pub mod mouse;
mod touchpad;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

use desktop::system::Key;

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

static CHARACTERS: Lock<Waiting<Key>> = Lock::new(Waiting::new(Key { character: 0, has_events: false }));
static EVENTS: Lock<Waiting<u16>> = Lock::new(Waiting::new(0));

/// The serial port only has characters.
pub fn push(character: u8) {
    put(Key { character, has_events: false });
}

pub fn push_from_keyboard(character: u8) {
    put(Key { character, has_events: true });
}

fn put(key: Key) {
    static DROPPED: AtomicU64 = AtomicU64::new(0);
    let has_room = CHARACTERS.lock().put(key);
    crate::desktop::wake();
    if !has_room && DROPPED.fetch_add(1, Relaxed) < MOST_REPORTS {
        log!("[kbd] nobody reads the keyboard: a character was dropped");
    }
}

pub fn push_event(event: u16) {
    EVENTS.lock().put(event);
    crate::desktop::wake();
}

pub fn next_character() -> Option<Key> {
    CHARACTERS.lock().take()
}

pub fn next_event() -> Option<u16> {
    EVENTS.lock().take()
}

pub fn control(line: &[u8]) -> Option<()> {
    let mut words = str::from_utf8(line).ok()?.split_ascii_whitespace();
    match words.next() {
        None => {}
        Some("pointer") => {
            let [x, y, buttons] = [(); 3].map(|()| words.next().and_then(|word| word.parse().ok()));
            mouse::put_at(x?, y?, buttons?);
            crate::desktop::wake();
        }
        Some("wheel") => mouse::turn_wheel(words.next()?.parse().ok()?),
        Some("key") => {
            words.try_for_each(|word| u8::from_str_radix(word, 16).ok().map(keyboard::take_byte))?;
        }
        _ => return None,
    }
    Some(())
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
