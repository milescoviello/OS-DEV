use alloc::vec::Vec;
use core::fmt::{self, Write};

use super::process::{Process, Usage};
use crate::memory::PAGE;
use crate::processes::{self, activity, names};
use crate::task::Task;
use crate::{cpu, mappings, timer};

const SHORT_NAME: usize = 15;
const FIRST_TERMINAL: u32 = 136 << 8;

/// `top` and `pidof` look for the last part of a program's path, of which Linux keeps so much.
pub fn short_name(process: processes::Process) -> Vec<u8> {
    let names = names(process);
    let (path, title) = (names.path.get(), names.title.get());
    let is_own_name = !title.contains(&b'/') && !title.starts_with(b" ");
    let whole = if is_own_name { &title[..] } else { path.bytes() };
    let mut name = whole.rsplit(|&byte| byte == b'/').next().unwrap_or_default().to_vec();
    name.truncate(SHORT_NAME);
    name
}

impl Process {
    pub fn linux_status(&self, usage: &Usage, out: &mut impl Write) -> fmt::Result {
        const KIB: u64 = 1024;
        let process = self.process();
        let name = short_name(process);
        writeln!(out, "Name:\t{}\nUmask:\t{:04o}", name.escape_ascii(), process.umask())?;
        let state = self.letter();
        let long = match state {
            'R' => "running",
            'T' => "stopped",
            'Z' => "zombie",
            _ => "sleeping",
        };
        let (id, threads) = (process.id(), process.with_tasks(|tasks| tasks.count()));
        writeln!(out, "State:\t{state} ({long})\nTgid:\t{id}\nNgid:\t0\nPid:\t{id}\nPPid:\t{}", process.parent())?;
        writeln!(out, "TracerPid:\t0\nUid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\nFDSize:\t1024\nGroups:\t0")?;
        writeln!(out, "VmSize:\t{:8} kB", mappings::bytes(process) / KIB)?;
        writeln!(out, "VmRSS:\t{:8} kB\nVmData:\t{:8} kB", usage.resident * PAGE / KIB, usage.heap_bytes / KIB)?;
        writeln!(out, "Threads:\t{threads}\nCpus_allowed_list:\t0-{}", cpu::count() - 1)
    }

    /// The fields have no names, so all that Linux has are here, up to the one for the CPU.
    pub fn linux_statistics(&self, usage: &Usage, out: &mut impl Write) -> fmt::Result {
        use core::sync::atomic::Ordering::Relaxed;
        const TICK_NS: u64 = 10_000_000;
        let process = self.process();
        let [own, children] =
            [process.used(), process.used_by_children()].map(|used| used.user_and_system_ns().map(|ns| ns / TICK_NS));
        let faults = activity(process);
        let (minor, major) = (faults.minor_faults.load(Relaxed), faults.major_faults.load(Relaxed));
        let terminal = process.terminal().map_or(0, |terminal| FIRST_TERMINAL + terminal as u32);
        let (threads, nice) = process.with_tasks(|tasks: &mut dyn Iterator<Item = &Task>| {
            tasks.fold((0, 0), |(count, nice), task| (count + 1, if count == 0 { task.nice } else { nice }))
        });
        let start = process.start_ms() / timer::TICK_MS;
        let name = short_name(process);
        write!(out, "{} ({}) {} ", process.id(), name.escape_ascii(), self.letter())?;
        write!(out, "{} {} {} {terminal} -1 0 ", process.parent(), process.group(), process.session())?;
        write!(out, "{minor} 0 {major} 0 {} {} {} {} ", own[0], own[1], children[0], children[1])?;
        write!(out, "{} {nice} {threads} 0 {start} ", 20 + nice)?;
        let (code, stack) = (process.entry() & !(PAGE - 1), process.first_stack());
        write!(out, "{} {} {} ", mappings::bytes(process), usage.resident, u64::MAX)?;
        write!(out, "{code} {} {stack}", code + PAGE)?;
        writeln!(out, " 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 0")
    }
}

fn text(words: impl Iterator<Item = u32>, out: &mut dyn Write) -> fmt::Result {
    let bytes = words.flat_map(u32::to_le_bytes).take_while(|&byte| byte != 0);
    bytes.skip_while(|&byte| byte == b' ').try_for_each(|byte| out.write_char(byte.into()))
}

pub fn processors(out: &mut impl Write, cpuid: impl Fn(u32) -> [u32; 4]) -> fmt::Result {
    const BRAND: core::ops::RangeInclusive<u32> = 0x8000_0002..=0x8000_0004;
    const FLAGS: [(usize, u32, &str); 22] = [
        (3, 0, "fpu"),
        (3, 4, "tsc"),
        (3, 5, "msr"),
        (3, 6, "pae"),
        (3, 8, "cx8"),
        (3, 9, "apic"),
        (3, 15, "cmov"),
        (3, 23, "mmx"),
        (3, 24, "fxsr"),
        (3, 25, "sse"),
        (3, 26, "sse2"),
        (2, 0, "pni"),
        (2, 9, "ssse3"),
        (2, 12, "fma"),
        (2, 13, "cx16"),
        (2, 19, "sse4_1"),
        (2, 20, "sse4_2"),
        (2, 22, "movbe"),
        (2, 23, "popcnt"),
        (2, 25, "aes"),
        (2, 28, "avx"),
        (2, 30, "rdrand"),
    ];
    let [_, b, c, d] = cpuid(0);
    let features = cpuid(1);
    let version = features[0];
    let (family, model) = (version >> 8 & 15, version >> 4 & 15);
    let model = if family == 6 || family == 15 { model | version >> 12 & 0xF0 } else { model };
    let family = if family == 15 { family + (version >> 20 & 0xFF) } else { family };
    for index in 0..cpu::count() {
        write!(out, "processor\t: {index}\nvendor_id\t: ")?;
        text([b, d, c].into_iter(), out)?;
        write!(out, "\ncpu family\t: {family}\nmodel\t\t: {model}\nmodel name\t: ")?;
        text(BRAND.flat_map(&cpuid), out)?;
        let mhz = timer::cycles_per_ms() / 1000;
        writeln!(out, "\nstepping\t: {}\ncpu MHz\t\t: {mhz}.000", version & 15)?;
        writeln!(out, "physical id\t: 0\nsiblings\t: {}\ncore id\t\t: {index}", cpu::count())?;
        write!(out, "cpu cores\t: {}\napicid\t\t: {index}\nflags\t\t:", cpu::count())?;
        for (_, _, name) in FLAGS.iter().filter(|(word, bit, _)| features[*word] >> bit & 1 != 0) {
            write!(out, " {name}")?;
        }
        writeln!(out, "\nbogomips\t: {}.00\naddress sizes\t: 48 bits physical, 48 bits virtual\n", mhz * 2)?;
    }
    Ok(())
}
