use core::ffi::c_int;

use super::Process;
use crate::{futex, user};

const WANTED: u32 = 0x8000_0000;
const OWNER_DIED: u32 = 0x4000_0000;
const OWNER: u32 = 0x3FFF_FFFF;

struct Gone {
    process: Process,
    id: c_int,
}

impl Gone {
    fn release(&self, address: u64) {
        let mut word = [0; 4];
        if !address.is_multiple_of(4) || !user::read(address, &mut word) {
            return;
        }
        let value = u32::from_ne_bytes(word);
        let left = if self.process.is_linux() { value & WANTED } else { value };
        if value & OWNER == self.id.cast_unsigned() && user::write(address, &(left | OWNER_DIED).to_ne_bytes()) {
            futex::wake(self.process, address, 1);
        }
    }

    fn release_counted(&self, list: u64) -> Option<()> {
        const MOST: usize = 8;
        let mut words = [0; 1 + MOST];
        user::read_words(list, &mut words).then_some(())?;
        let [count, held @ ..] = words;
        let count = (count as u32).cast_signed().clamp(0, MOST as i32) as usize;
        held[..count].iter().for_each(|&address| self.release(address));
        Some(())
    }

    /// The next one is read before a lock is released, because its new owner puts it into a list of its own.
    fn release_linked(&self, head: u64) -> Option<()> {
        const MOST: usize = 2048;
        const FLAG: u64 = 1;
        let mut words = [0; 3];
        user::read_words(head, &mut words).then_some(())?;
        let [first, offset, being_changed] = words;
        let release = |entry: u64| self.release((entry & !FLAG).wrapping_add(offset));
        let mut entry = first;
        for _ in 0..MOST {
            if entry & !FLAG == head {
                break;
            }
            let mut next = [0];
            let has_next = user::read_words(entry & !FLAG, &mut next);
            release(entry);
            has_next.then_some(())?;
            [entry] = next;
        }
        if being_changed != 0 {
            release(being_changed);
        }
        Some(())
    }
}

pub fn release(process: Process, id: c_int, list: u64) {
    let gone = Gone { process, id };
    if list != 0 {
        _ = if process.is_linux() { gone.release_linked(list) } else { gone.release_counted(list) };
    }
}
