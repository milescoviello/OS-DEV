use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::fmt::{self, Write};
use core::ops::Range;
use core::sync::atomic::Ordering::Relaxed;

use super::super::binds::{self, Rules};
use super::kernel::{Text, WaitsIn};
use super::window::Window;
use crate::cpu::Registers;
use crate::files::volumes;
use crate::mappings::layout::Layout;
use crate::memory::space;
use crate::memory::space::WorkingSet;
use crate::processes::identity::{self, Identity};
use crate::processes::{self, activity, limits, memory_use, names, rights, trace as tracing};
use crate::signals::{self, CONTINUE, STOP};
use crate::task::{self, Task, account};
use crate::{descriptors, mappings, storage, trace};

const PAGE: u64 = 4096;
const STATES: [&str; 5] = ["ready", "running", "blocked", "dead", "stopped"];
const LETTERS: [u8; 5] = *b"RRSZT";

pub const FILES: [&[u8]; 29] = [
    b"auxv",
    b"cgroup",
    b"cmdline",
    b"comm",
    b"ctl",
    b"cwd",
    b"environ",
    b"exe",
    b"fd",
    b"io",
    b"limits",
    b"maps",
    b"mem",
    b"mountinfo",
    b"mounts",
    b"oom_score",
    b"oom_score_adj",
    b"pagemap",
    b"regs",
    b"root",
    b"sigfd",
    b"smaps",
    b"sstrace",
    b"stat",
    b"statm",
    b"status",
    b"strace",
    b"wchan",
    b"wss",
];

pub const MOUNTS: &str = "/dev/sda2 / ext2 rw,relatime 0 0\n\
    proc /proc proc rw,nosuid,nodev,noexec,relatime 0 0\n\
    devtmpfs /dev devtmpfs rw,nosuid,mode=755 0 0\n\
    tmpfs /dev/shm tmpfs rw,nosuid,nodev 0 0\n\
    sysfs /sys sysfs rw,nosuid,nodev,noexec,relatime 0 0\n";
pub const MOUNTS_WITH_NUMBERS: &str = "15 1 8:1 / / rw,relatime - ext2 /dev/sda2 rw\n\
    16 15 0:15 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw\n\
    17 15 0:16 / /dev rw,nosuid - devtmpfs devtmpfs rw,mode=755\n\
    18 17 0:17 / /dev/shm rw,nosuid,nodev - tmpfs tmpfs rw\n\
    19 15 0:18 / /sys rw,nosuid,nodev,noexec,relatime - sysfs sysfs rw\n";

pub fn print_mounts(out: &mut impl Write, mounts: &str) -> fmt::Result {
    const ROOT: usize = 1;
    let Some((name, (major, minor))) = storage::names::of_volume(ROOT) else { return out.write_str(mounts) };
    let mounts = mounts.replace("/dev/sda2", &format!("/dev/{name}"));
    out.write_str(&mounts.replace(" 8:1 ", &format!(" {major}:{minor} ")))
}

pub fn print_all_mounts(out: &mut impl Write) -> fmt::Result {
    print_mounts(out, MOUNTS)?;
    print_mounted(out)
}

fn seen(path: &[u8]) -> Text<'_> {
    Text(path.strip_prefix(b"/disk2").filter(|rest| rest.starts_with(b"/")).unwrap_or(path))
}

fn how(rules: &Rules) -> String {
    let words = [
        (true, if rules.is_read_only { "ro" } else { "rw" }),
        (rules.ignores_set_ids, "nosuid"),
        (rules.has_no_devices, "nodev"),
        (rules.runs_nothing, "noexec"),
        (true, "relatime"),
    ];
    words.iter().filter(|(is_shown, _)| *is_shown).map(|(_, word)| *word).collect::<Vec<_>>().join(",")
}

fn print_mounted(out: &mut impl Write) -> fmt::Result {
    binds::mounted().iter().try_for_each(|mounted| {
        let how = how(&mounted.rules);
        let (source, target) = (seen(mounted.source.bytes()), seen(mounted.to.bytes()));
        writeln!(out, "{source} {target} {} {how} 0 0", mounted.kind)
    })
}

fn print_mounted_with_numbers(out: &mut impl Write) -> fmt::Result {
    const FIRST: usize = 20;
    (FIRST..).zip(binds::mounted()).try_for_each(|(number, mounted)| {
        let (how, volume) = (how(&mounted.rules), if mounted.rules.is_read_only { "ro" } else { "rw" });
        let (source, target) = (seen(mounted.source.bytes()), seen(mounted.to.bytes()));
        let [major, minor] = volumes::number_of(mounted.from.bytes());
        write!(out, "{number} 15 {major}:{minor} / {target} {how} - ")?;
        writeln!(out, "{} {source} {volume}", mounted.kind)
    })
}

pub fn has(file: &[u8]) -> bool {
    FILES.contains(&file) || file.starts_with(b"mem/")
}

fn number(digits: &[u8]) -> Option<c_int> {
    let is_number = digits.first()? != &b'0' && digits.iter().all(u8::is_ascii_digit);
    core::str::from_utf8(digits).ok().filter(|_| is_number)?.parse().ok()
}

pub fn is_asked_by_linux() -> bool {
    processes::Process::current().is_some_and(processes::Process::is_linux)
}

pub fn of_directory(below_proc: &[u8]) -> Option<c_int> {
    if below_proc != b"self" {
        return number(below_proc);
    }
    Some(processes::Process::current().map_or_else(task::id, processes::Process::id))
}

pub fn owner(id: c_int) -> Option<Identity> {
    Process::find(id).map(|found| identity::of(found.process))
}

pub fn is_private(file: &[u8]) -> bool {
    const PRIVATE: [&[u8]; 10] =
        [b"auxv", b"environ", b"io", b"maps", b"mem", b"pagemap", b"regs", b"smaps", b"sstrace", b"strace"];
    PRIVATE.contains(&file) || file.starts_with(b"mem/")
}

/// The programs of this system read a list there instead.
pub fn with_descriptors(below_proc: &[u8]) -> Option<processes::Process> {
    let (id, _) = split(below_proc.strip_suffix(b"/").unwrap_or(below_proc)).filter(|(_, file)| *file == b"fd")?;
    Process::find(id).map(|found| found.process).filter(|_| is_asked_by_linux())
}

pub fn is_there(id: c_int) -> bool {
    Process::find(id).is_some()
}

pub fn split(below_proc: &[u8]) -> Option<(c_int, &[u8])> {
    let cut = |path: &[u8]| path.iter().position(|&byte| byte == b'/');
    let slash = cut(below_proc)?;
    let (process, file) = (of_directory(&below_proc[..slash])?, &below_proc[slash + 1..]);
    let of_thread = file.strip_prefix(b"task/").and_then(|rest| {
        let slash = cut(rest)?;
        Some((number(&rest[..slash])?, &rest[slash + 1..])).filter(|(_, file)| !file.is_empty())
    });
    Some(of_thread.unwrap_or((process, file))).filter(|(_, file)| !file.is_empty())
}

pub struct Process {
    id: c_int,
    state: usize,
    waits_in: u64,
    process: processes::Process,
}

pub struct Usage {
    pub resident: u64,
    pub heap_bytes: u64,
}

pub fn sizes(out: &mut impl Write, usage: &Usage) -> fmt::Result {
    let (resident, heap) = (usage.resident, usage.heap_bytes / PAGE);
    writeln!(out, "{} {resident} 0 0 0 {heap} 0", resident + heap)
}

pub fn working_set(out: &mut impl Write, id: c_int, pages: &WorkingSet) -> fmt::Result {
    let WorkingSet { resident, referenced, dirty, writable } = pages;
    writeln!(out, "Pid:\t{id}\nResident:\t{resident} pages\nResidentKB:\t{}", resident * PAGE / 1024)?;
    writeln!(out, "Referenced:\t{referenced} pages (accessed since clearref)")?;
    writeln!(out, "Dirty:\t{dirty} pages (written)\nWritable:\t{writable} pages")
}

pub fn transfers(out: &mut impl Write, read: u64, written: u64) -> fmt::Result {
    writeln!(out, "rchar: {read}\nwchar: {written}\nread_bytes: {read}\nwrite_bytes: {written}")
}

pub struct Statistics<'a> {
    pub id: c_int,
    pub title: Text<'a>,
    pub state: usize,
    pub parent: c_int,
    pub group: c_int,
    pub session: c_int,
    pub faults: [u64; 2],
    pub user_ms: u64,
    pub system_ms: u64,
    pub nice: c_int,
    pub usage: Usage,
}

pub fn statistics(out: &mut impl Write, process: &Statistics) -> fmt::Result {
    let Statistics { id, title, state, parent, group, session, faults: [minor, major], nice, usage, .. } = process;
    let letter = char::from(LETTERS[*state]);
    let (user, system) = (process.user_ms / 10, process.system_ms / 10);
    write!(out, "{id} ({title}) {letter} {parent} {group} {session} 0 0 0 {minor} 0 {major} 0 {user} {system} ")?;
    writeln!(out, "0 0 20 {nice} 1 0 0 {} {}", usage.heap_bytes, usage.resident)
}

pub fn registers(out: &mut impl Write, registers: Option<&Registers>) -> fmt::Result {
    let Some(r) = registers else {
        return writeln!(out, "  (no saved trap frame — the task has not entered ring 3)");
    };
    let pairs = [
        (("rip", r.rip), ("rsp", r.rsp)),
        (("rbp", r.rbp), ("rfl", r.rflags)),
        (("rax", r.rax), ("rbx", r.rbx)),
        (("rcx", r.rcx), ("rdx", r.rdx)),
        (("rsi", r.rsi), ("rdi", r.rdi)),
        (("r8 ", r.r8), ("r9 ", r.r9)),
        (("r10", r.r10), ("r11", r.r11)),
        (("r12", r.r12), ("r13", r.r13)),
        (("r14", r.r14), ("r15", r.r15)),
        (("cs", r.cs), ("ss", r.ss)),
    ];
    pairs.iter().try_for_each(|((a, a_value), (b, b_value))| writeln!(out, "  {a}={a_value:016x}  {b}={b_value:016x}"))
}

pub fn steps(out: &mut impl Write, steps: &[u64]) -> fmt::Result {
    writeln!(out, "  #  INSTRUCTION POINTER")?;
    if steps.is_empty() {
        writeln!(out, "  (none — sys_singlestep(n) first)")?;
    }
    steps.iter().enumerate().try_for_each(|(at, step)| writeln!(out, "  {at}  0x{:08x}", *step as u32))
}

/// `40000000/64` is the address in hex and how many bytes to show.
pub fn memory(out: &mut impl Write, wanted: &[u8], byte_at: impl Fn(u64) -> Option<u8>) -> fmt::Result {
    const LINE: u64 = 16;
    const MOST: u64 = 256;
    const DEFAULT: u64 = 64;
    let hex = |byte: &u8| char::from(*byte).to_digit(16).map(u64::from);
    let address = wanted.iter().map_while(hex).fold(0u64, |address, digit| address << 4 | digit);
    let rest = &wanted[wanted.iter().map_while(hex).count()..];
    let digits = rest.strip_prefix(b"/").unwrap_or_default().iter().take_while(|byte| byte.is_ascii_digit());
    let len = digits.fold(0u64, |len, digit| len.saturating_mul(10).saturating_add(u64::from(digit - b'0')));
    let end = address.wrapping_add(if len == 0 { DEFAULT } else { len.min(MOST) });
    let count = end.wrapping_sub(address);
    for line in (0..count).step_by(LINE as usize) {
        write!(out, "  {:08x}: ", address.wrapping_add(line) as u32)?;
        let mut shown = [b'.'; LINE as usize];
        for column in 0..LINE {
            match byte_at(address.wrapping_add(line + column)).filter(|_| line + column < count) {
                _ if line + column >= count => write!(out, "   ")?,
                Some(byte) => {
                    write!(out, "{byte:02x} ")?;
                    if (b' '..0x7F).contains(&byte) {
                        shown[column as usize] = byte;
                    }
                }
                None => write!(out, ".. ")?,
            }
        }
        writeln!(out, " |{}|", Text(&shown[..(count - line).min(LINE) as usize]))?;
    }
    Ok(())
}

const WORD: u64 = 8;

fn word_at(root: u64, address: u64) -> u64 {
    u64::from_le_bytes([0, 1, 2, 3, 4, 5, 6, 7].map(|at| space::user_byte(root, address + at).unwrap_or(0)))
}

impl Process {
    pub fn find(id: c_int) -> Option<Self> {
        let found = account::of_program(id)?;
        let state = usize::try_from(found.state).ok().filter(|&state| state < STATES.len()).unwrap_or(0);
        Some(Self { id, state, waits_in: found.wchan, process: processes::Process::of(found.proc_.cast())? })
    }

    pub fn process(&self) -> processes::Process {
        self.process
    }

    pub fn letter(&self) -> char {
        LETTERS[self.state].into()
    }

    pub fn id(&self) -> c_int {
        self.id
    }

    pub fn is_running(&self) -> bool {
        Some(self.process) == processes::Process::current()
    }

    fn pages(&self) -> WorkingSet {
        self.process.visit().root().map(space::working_set).unwrap_or_default()
    }

    fn usage(&self) -> Usage {
        Usage { resident: self.pages().resident, heap_bytes: mappings::heap::size(self.process) }
    }

    fn status(&self, out: &mut Window) -> fmt::Result {
        let title = names(self.process).title.get();
        writeln!(out, "Name:\t{}\nPid:\t{}\nState:\t{}", Text(&title), self.id, STATES[self.state])?;
        let (heap, regions) = (mappings::heap::size(self.process), mappings::count(self.process));
        writeln!(out, "HeapKB:\t{}\nMmapRegions:\t{regions}", heap / 1024)?;
        write!(out, "Pledge:\t")?;
        rights::print(self.process, out)?;
        writeln!(out)
    }

    fn statistics(&self, out: &mut Window) -> fmt::Result {
        let process = self.process;
        let title = names(process).title.get();
        let nice =
            process.with_tasks(|tasks: &mut dyn Iterator<Item = &Task>| tasks.next().map_or(0, |task| task.nice));
        let [user_ms, system_ms] = process.used().user_and_system_ns().map(|ns| ns / 1_000_000);
        let activity = activity(process);
        let of = Statistics {
            id: self.id,
            title: Text(&title),
            state: self.state,
            parent: process.parent(),
            group: process.group(),
            session: process.session(),
            faults: [&activity.minor_faults, &activity.major_faults].map(|count| count.load(Relaxed)),
            user_ms,
            system_ms,
            nice,
            usage: self.usage(),
        };
        statistics(out, &of)
    }

    fn transfers(&self, out: &mut Window) -> fmt::Result {
        let activity = activity(self.process);
        transfers(out, activity.read.load(Relaxed), activity.written.load(Relaxed))
    }

    fn registers(&self, out: &mut Window) -> fmt::Result {
        // SAFETY: a process keeps its first task, and the frame is on the kernel stack of that task.
        registers(out, unsafe { self.process.main_task().as_ref().and_then(|task| task.uframe.as_ref()) })
    }

    fn steps(&self, out: &mut Window) -> fmt::Result {
        let mut taken = [0; 64];
        let count = tracing::steps(self.process, &mut taken);
        steps(out, &taken[..count])
    }

    fn command(&self, out: &mut Window) -> fmt::Result {
        let names = names(self.process);
        let (title, argument) = (names.title.get(), names.argument.get());
        let space = if argument.is_empty() { "" } else { " " };
        writeln!(out, "{}{space}{}", Text(&title), Text(&argument))
    }

    fn auxiliary_vector(&self, out: &mut Window) -> fmt::Result {
        const MOST_WORDS: usize = 4096;
        let visit = self.process.visit();
        let Some(root) = visit.root() else { return Ok(()) };
        let word = |address| word_at(root, address);
        let arguments = self.process.first_stack() + WORD;
        let variables = arguments + (word(arguments - WORD).min(PAGE) + 1) * WORD;
        let mut words = (variables..).step_by(WORD as usize).take(MOST_WORDS).map(word).skip_while(|&word| word != 0);
        _ = words.next();
        while let Some([kind, value]) = words.next().zip(words.next()).map(<[u64; 2]>::from) {
            out.add(&kind.to_le_bytes())?;
            out.add(&value.to_le_bytes())?;
            if kind == 0 {
                break;
            }
        }
        Ok(())
    }

    /// The variables lie before the arguments, and those reach to the end of the stack.
    fn texts_at_start(&self, out: &mut Window, choose: impl Fn([u64; 2]) -> Range<u64>) -> fmt::Result {
        let visit = self.process.visit();
        let Some(root) = visit.root() else { return Ok(()) };
        let byte = |address| space::user_byte(root, address);
        let word = |address: u64| word_at(root, address);
        let arguments = self.process.first_stack() + WORD;
        let variables = arguments + (word(arguments - WORD).min(PAGE) + 1) * WORD;
        let first = [arguments, variables].map(word);
        if !first.into_iter().all(|text| Layout::of(self.process).stack.contains(&text)) {
            return Ok(());
        }
        choose(first).map_while(byte).try_for_each(|byte| out.add(&[byte]))
    }

    pub fn print(&self, file: &[u8], out: &mut Window) -> fmt::Result {
        let process = self.process;
        match file {
            b"status" if is_asked_by_linux() => self.linux_status(&self.usage(), out),
            b"stat" if is_asked_by_linux() => self.linux_statistics(&self.usage(), out),
            b"comm" if is_asked_by_linux() => writeln!(out, "{}", Text(&self.linux_name())),
            b"status" => self.status(out),
            b"stat" => self.statistics(out),
            b"io" => self.transfers(out),
            b"statm" => sizes(out, &self.usage()),
            b"wchan" => write!(out, "{}", WaitsIn(self.waits_in, "0")),
            b"cwd" => writeln!(out, "{}", Text(&names(process).directory.get())),
            b"exe" => writeln!(out, "{}", Text(&names(process).path.get())),
            b"root" => writeln!(out, "/"),
            b"mountinfo" => {
                print_mounts(out, MOUNTS_WITH_NUMBERS)?;
                print_mounted_with_numbers(out)
            }
            b"mounts" => print_all_mounts(out),
            b"cgroup" => writeln!(out, "0::/"),
            b"wss" => working_set(out, self.id, &self.pages()),
            b"oom_score" => writeln!(out, "{}", memory_use::score(process).unwrap_or(0).max(0)),
            b"oom_score_adj" => writeln!(out, "{}", memory_use::change(process)),
            b"strace" => trace::print_calls(self.id, out),
            b"regs" => self.registers(out),
            b"sstrace" => self.steps(out),
            b"maps" => mappings::print_maps(process, out),
            b"comm" => writeln!(out, "{}", Text(&names(process).title.get())),
            b"limits" => limits::print(process, out),
            b"auxv" if process.is_linux() => self.auxiliary_vector(out),
            b"auxv" => out.add(&auxiliary_vector(process.entry())),
            b"smaps" => mappings::print_usage(process, out),
            b"pagemap" => mappings::print_pages(process, out),
            b"fd" => descriptors::print_all(process, out),
            b"cmdline" if process.is_linux() => {
                self.texts_at_start(out, |[arguments, _]| arguments..Layout::of(process).stack.end)
            }
            b"cmdline" => self.command(out),
            b"environ" if process.is_linux() => self.texts_at_start(out, |[arguments, variables]| variables..arguments),
            b"environ" => Ok(()),
            _ => {
                let wanted = file.strip_prefix(b"mem/").unwrap_or_default();
                let visit = process.visit();
                memory(out, wanted, |address| space::user_byte(visit.root()?, address))
            }
        }
    }

    pub fn control(&self, command: &[u8]) -> Option<()> {
        match command {
            b"kill" => self.process.kill(),
            b"stop" => signals::send(self.process, STOP),
            b"cont" => signals::send(self.process, CONTINUE),
            b"trace" | b"untrace" => tracing::set_logged(self.process, command == b"trace"),
            b"clearref" => self.process.visit().root().map_or((), space::clear_accessed),
            _ => return None,
        }
        Some(())
    }

    pub fn set_oom_adjustment(&self, text: &[u8]) {
        let (sign, digits) = text.strip_prefix(b"-").map_or((1, text), |digits| (-1, digits));
        let digits = digits.iter().take_while(|byte| byte.is_ascii_digit());
        let value = digits.fold(0i32, |value, digit| value.saturating_mul(10).saturating_add(i32::from(digit - b'0')));
        memory_use::set_change(self.process, sign * value);
    }
}

fn auxiliary_vector(entry: u64) -> [u8; 144] {
    const TICKS_PER_SECOND: u64 = 100;
    let facts = [(6, PAGE), (9, entry), (17, TICKS_PER_SECOND), (11, 0), (12, 0), (13, 0), (14, 0), (23, 0), (0, 0)];
    let mut bytes = [0; 144];
    let words = facts.into_iter().flat_map(|(number, value): (u64, u64)| [number, value]);
    bytes.as_chunks_mut().0.iter_mut().zip(words).for_each(|(place, word)| *place = word.to_le_bytes());
    bytes
}
