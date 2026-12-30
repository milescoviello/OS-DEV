use core::ffi::{c_char, c_long};
use core::fmt::{self, Write};

use super::process::{Process, Usage};
use crate::files::{self, Path, volumes};
use crate::ipc::file_lock::{self, Owner};
use crate::linux_calls::filters;
use crate::memory::PAGE;
use crate::processes::names::LinuxName;
use crate::processes::{activity, identity, names, tracees};
use crate::task::Task;
use crate::{cpu, mappings, timer};

const FIRST_TERMINAL: u32 = 136 << 8;

impl Process {
    pub fn linux_name(&self) -> LinuxName {
        let of_thread = self.process().with_tasks(|tasks| {
            let mut own = tasks.filter(|task| task.id == self.id());
            own.next().map(|task| LinuxName::from(task.name.map(c_char::cast_unsigned))).filter(|name| !name.is_empty())
        });
        of_thread.unwrap_or_else(|| names(self.process()).in_linux.get())
    }

    fn state_letter(&self) -> char {
        if tracees::is_stopped(self.id()) { 't' } else { self.letter() }
    }

    pub fn linux_status(&self, usage: &Usage, out: &mut impl Write) -> fmt::Result {
        const KIB: u64 = 1024;
        let process = self.process();
        let name = self.linux_name();
        writeln!(out, "Name:\t{}\nUmask:\t{:04o}", name.escape_ascii(), process.umask())?;
        let state = self.state_letter();
        let long = match state {
            't' => "tracing stop",
            'R' => "running",
            'T' => "stopped",
            'Z' => "zombie",
            _ => "sleeping",
        };
        let (id, threads) = (process.id(), process.with_tasks(|tasks| tasks.count()));
        let (thread, parent) = (self.id(), process.living_parent());
        writeln!(out, "State:\t{state} ({long})\nTgid:\t{id}\nNgid:\t0\nPid:\t{thread}\nPPid:\t{parent}")?;
        writeln!(out, "TracerPid:\t{}", tracees::tracer_of(thread))?;
        let who = identity::of(process);
        for (name, ids) in [("Uid", who.user), ("Gid", who.group)] {
            writeln!(out, "{name}:\t{}\t{}\t{}\t{1}", ids.real, ids.effective, ids.saved)?;
        }
        write!(out, "FDSize:\t1024\nGroups:\t")?;
        who.groups.all().iter().try_for_each(|group| write!(out, "{group} "))?;
        writeln!(out)?;
        let own = who.capabilities;
        let sets = [("Inh", own.inheritable), ("Prm", own.permitted), ("Eff", own.effective), ("Bnd", own.bounding)];
        sets.iter().chain([&("Amb", 0)]).try_for_each(|(name, set)| writeln!(out, "Cap{name}:\t{set:016x}"))?;
        let filters = filters::mode_of(self.process().main_task());
        writeln!(out, "NoNewPrivs:\t{}\nSeccomp:\t{filters}", u8::from(who.never_gains))?;
        writeln!(out, "VmSize:\t{:8} kB", mappings::bytes(process) / KIB)?;
        writeln!(out, "VmLck:\t{:8} kB", mappings::programs::locked_bytes(process) / KIB)?;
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
        let name = self.linux_name();
        write!(out, "{} ({}) {} ", self.id(), name.escape_ascii(), self.state_letter())?;
        write!(out, "{} {} {} {terminal} -1 0 ", process.living_parent(), process.group(), process.session())?;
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

const BASIC: u32 = 1;
const MORE: u32 = 7;
const LARGEST: u32 = 0x8000_0000;
const LONG: u32 = 0x8000_0001;
const SIZES: u32 = 0x8000_0008;
const EBX: usize = 1;
const ECX: usize = 2;
const EDX: usize = 3;
const FLAGS: [(u32, usize, u32, &str); 40] = [
    (BASIC, EDX, 0, "fpu"),
    (BASIC, EDX, 4, "tsc"),
    (BASIC, EDX, 5, "msr"),
    (BASIC, EDX, 6, "pae"),
    (BASIC, EDX, 8, "cx8"),
    (BASIC, EDX, 9, "apic"),
    (BASIC, EDX, 15, "cmov"),
    (BASIC, EDX, 19, "clflush"),
    (BASIC, EDX, 23, "mmx"),
    (BASIC, EDX, 24, "fxsr"),
    (BASIC, EDX, 25, "sse"),
    (BASIC, EDX, 26, "sse2"),
    (LONG, EDX, 11, "syscall"),
    (LONG, EDX, 20, "nx"),
    (LONG, EDX, 26, "pdpe1gb"),
    (LONG, EDX, 27, "rdtscp"),
    (LONG, EDX, 29, "lm"),
    (BASIC, ECX, 0, "pni"),
    (BASIC, ECX, 1, "pclmulqdq"),
    (BASIC, ECX, 9, "ssse3"),
    (BASIC, ECX, 12, "fma"),
    (BASIC, ECX, 13, "cx16"),
    (BASIC, ECX, 19, "sse4_1"),
    (BASIC, ECX, 20, "sse4_2"),
    (BASIC, ECX, 22, "movbe"),
    (BASIC, ECX, 23, "popcnt"),
    (BASIC, ECX, 25, "aes"),
    (BASIC, ECX, 26, "xsave"),
    (BASIC, ECX, 28, "avx"),
    (BASIC, ECX, 29, "f16c"),
    (BASIC, ECX, 30, "rdrand"),
    (LONG, ECX, 0, "lahf_lm"),
    (LONG, ECX, 5, "abm"),
    (MORE, EBX, 3, "bmi1"),
    (MORE, EBX, 5, "avx2"),
    (MORE, EBX, 8, "bmi2"),
    (MORE, EBX, 9, "erms"),
    (MORE, EBX, 18, "rdseed"),
    (MORE, EBX, 19, "adx"),
    (MORE, EBX, 29, "sha_ni"),
];

pub fn locks(out: &mut impl Write) -> fmt::Result {
    for (number, lock) in (1..).zip(file_lock::all()) {
        let (kind, id) = match (lock.range, lock.owner) {
            (None, Owner::Process(id)) => ("FLOCK ", id),
            (None, Owner::Opening(_)) => ("FLOCK ", -1),
            (Some(_), Owner::Process(id)) => ("POSIX ", id),
            (Some(_), Owner::Opening(_)) => ("OFDLCK", -1),
        };
        let access = if lock.is_for_writing { "WRITE" } else { "READ " };
        let path = lock.path.unwrap_or(Path::EMPTY);
        let [major, minor] = volumes::number_of(&path);
        let inode = files::status(&path, true).map_or(0, |(status, _)| status.inode);
        write!(out, "{number}: {kind} ADVISORY  {access} {id} {major:02x}:{minor:02x}:{inode} ")?;
        match lock.range {
            Some((start, c_long::MAX)) => writeln!(out, "{start} EOF")?,
            Some((start, end)) => writeln!(out, "{start} {}", end - 1)?,
            None => writeln!(out, "0 EOF")?,
        }
    }
    Ok(())
}

pub fn processors(out: &mut impl Write, cpuid: impl Fn(u32) -> [u32; 4]) -> fmt::Result {
    const BRAND: core::ops::RangeInclusive<u32> = 0x8000_0002..=0x8000_0004;
    let [last, b, c, d] = cpuid(0);
    let last_large = cpuid(LARGEST)[0];
    let ask = |leaf: u32| if leaf <= if leaf < LARGEST { last } else { last_large } { cpuid(leaf) } else { [0; 4] };
    let version = cpuid(BASIC)[0];
    let (family, model) = (version >> 8 & 15, version >> 4 & 15);
    let model = if family == 6 || family == 15 { model | version >> 12 & 0xF0 } else { model };
    let family = if family == 15 { family + (version >> 20 & 0xFF) } else { family };
    let [physical, linear, ..] = ask(SIZES)[0].to_le_bytes();
    let known = [BASIC, MORE, LONG].map(|leaf| (leaf, ask(leaf)));
    let has =
        |leaf: u32, word: usize, bit: u32| known.iter().any(|(own, words)| *own == leaf && words[word] >> bit & 1 != 0);
    for index in 0..cpu::count() {
        write!(out, "processor\t: {index}\nvendor_id\t: ")?;
        text([b, d, c].into_iter(), out)?;
        write!(out, "\ncpu family\t: {family}\nmodel\t\t: {model}\nmodel name\t: ")?;
        text(BRAND.flat_map(&cpuid), out)?;
        let mhz = timer::cycles_per_ms() / 1000;
        writeln!(out, "\nstepping\t: {}\ncpu MHz\t\t: {mhz}.000", version & 15)?;
        writeln!(out, "physical id\t: 0\nsiblings\t: {}\ncore id\t\t: {index}", cpu::count())?;
        write!(out, "cpu cores\t: {}\napicid\t\t: {index}\nflags\t\t:", cpu::count())?;
        for (_, _, _, name) in FLAGS.iter().filter(|(leaf, word, bit, _)| has(*leaf, *word, *bit)) {
            write!(out, " {name}")?;
        }
        writeln!(out, "\nbogomips\t: {}.00", mhz * 2)?;
        writeln!(out, "address sizes\t: {physical} bits physical, {linear} bits virtual\n")?;
    }
    Ok(())
}
