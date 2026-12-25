use core::ffi::{CStr, c_char, c_int, c_ulong};
use core::fmt::{self, Write as _};

use capi::export;

use crate::bindings::{app_t, app_title, registers, task_self};
use crate::cpu::is_from_ring_3;
use crate::lock::Lock;
use crate::symbols;
use crate::text::{Text, print_to};

const FUNCTIONS: usize = 64;
const PROGRAMS: usize = 16;
const NAME: usize = 23;
const SHOWN: usize = 24;
const LAST_LINE: usize = 40;

type Name = [u8; NAME];

struct Counts<Key, const SIZE: usize> {
    total: u32,
    counts: [(Key, u32); SIZE],
}

impl<Key: Copy + PartialEq, const SIZE: usize> Counts<Key, SIZE> {
    fn add(&mut self, key: Key) {
        self.total += 1;
        if let Some(entry) = self.counts.iter_mut().find(|(known, count)| *count == 0 || *known == key) {
            *entry = (key, entry.1 + 1);
        }
    }

    fn most_first(&self) -> impl Iterator<Item = (Key, u32)> {
        let mut left = self.counts;
        core::iter::from_fn(move || {
            let most = left.iter().map(|(_, count)| *count).max().filter(|&count| count > 0)?;
            let entry = left.iter_mut().find(|(_, count)| *count == most)?;
            Some((entry.0, core::mem::take(&mut entry.1)))
        })
    }
}

struct Profile {
    is_on: bool,
    kernel: Counts<c_ulong, FUNCTIONS>,
    programs: Counts<Name, PROGRAMS>,
}

impl Profile {
    const EMPTY: Self = Self {
        is_on: false,
        kernel: Counts { total: 0, counts: [(0, 0); FUNCTIONS] },
        programs: Counts { total: 0, counts: [([0; NAME], 0); PROGRAMS] },
    };

    fn control(&mut self, command: &[u8]) {
        match command {
            b"on" => *self = Self { is_on: true, ..Self::EMPTY },
            b"off" => self.is_on = false,
            b"reset" => *self = Self { is_on: self.is_on, ..Self::EMPTY },
            _ => {}
        }
    }

    fn print(&self, out: &mut Text) -> fmt::Result {
        let (kernel, programs) = (self.kernel.total, self.programs.total);
        let all = kernel + programs;
        let percent = |count: u32| u64::from(count) * 100 / u64::from(all.max(1));
        let state = if self.is_on { "ON" } else { "off" };
        writeln!(out, "profiling: {state}  samples {all} (kernel {kernel}, ring-3 {programs})")?;
        writeln!(out, "  SAMPLES   CPU%  KERNEL FUNCTION")?;
        if kernel == 0 {
            writeln!(out, "  (no kernel samples)")?;
        }
        for (function, count) in self.kernel.most_first().take(SHOWN) {
            if out.has_room_for(LAST_LINE) {
                writeln!(out, "  {count}    {}%   {}", percent(count), symbols::Name(function))?;
            }
        }
        writeln!(out, "\n  SAMPLES   CPU%  RING-3 PROCESS")?;
        if programs == 0 {
            writeln!(out, "  (no ring-3 samples)")?;
        }
        for (name, count) in self.programs.most_first() {
            if out.has_room_for(LAST_LINE) {
                let name = name.split(|&byte| byte == 0).next().unwrap_or_default();
                writeln!(out, "  {count}    {}%   {}", percent(count), name.escape_ascii())?;
            }
        }
        if all == 0 {
            writeln!(out, "  (`echo on > /proc/profile`, run something, then `echo off`)")?;
        }
        Ok(())
    }
}

static PROFILE: Lock<Profile> = Lock::new(Profile::EMPTY);

fn running_program() -> Name {
    let mut name = [0; NAME];
    name[0] = b'?';
    // SAFETY: the running task and its program stay while the interrupt that stopped them is handled.
    let title = unsafe {
        match task_self().as_ref() {
            Some(task) if !task.proc_.is_null() => app_title(task.proc_.cast::<app_t>()),
            _ => core::ptr::null(),
        }
    };
    if !title.is_null() {
        // SAFETY: a program's title is a C string.
        let title = unsafe { CStr::from_ptr(title) }.to_bytes();
        let len = title.len().min(NAME);
        if len > 0 {
            name[..len].copy_from_slice(&title[..len]);
        }
    }
    name
}

pub fn sample(registers: &registers) {
    let mut profile = PROFILE.lock();
    if !profile.is_on {
        return;
    }
    if is_from_ring_3(registers) {
        profile.programs.add(running_program());
    } else {
        profile.kernel.add(symbols::start_of_function(registers.rip));
    }
}

export! {
    unsafe fn prof_control(command: *const c_char) { PROFILE.lock().control(CStr::from_ptr(command).to_bytes()) }
    unsafe fn prof_format(out: *mut c_char, size: c_int) -> c_int {
        print_to(out, size, |out| PROFILE.lock().print(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_busiest_function_and_program_come_first() {
        let mut profile = Profile::EMPTY;
        profile.control(b"on");
        [7, 9, 9].into_iter().for_each(|function| profile.kernel.add(function));
        for title in ["shell", "doom", "doom"] {
            let mut name = [0; NAME];
            name[..title.len()].copy_from_slice(title.as_bytes());
            profile.programs.add(name);
        }
        assert!(profile.kernel.most_first().eq([(9, 2), (7, 1)]));
        profile.programs.counts[1].1 = 3;
        profile.kernel.counts = [(0, 0); FUNCTIONS];
        let mut room = [0; 1000];
        // SAFETY: the room is as large as the size passed with it.
        let len = unsafe { print_to(room.as_mut_ptr(), 1000, |out| profile.print(out)) };
        let printed: String = room[..len as usize].iter().map(|&byte| char::from(byte.cast_unsigned())).collect();
        assert!(printed.starts_with("profiling: ON  samples 6 (kernel 3, ring-3 3)\n"), "{printed}");
        assert!(printed.ends_with("RING-3 PROCESS\n  3    50%   doom\n  1    16%   shell\n"), "{printed}");
    }
}
