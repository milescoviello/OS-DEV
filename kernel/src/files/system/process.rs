use core::ffi::{CStr, c_int};
use core::fmt::{self, Write};

use super::kernel::{Text, WaitsIn};
use super::window::Window;
use crate::bindings::*;
use crate::mappings;
use crate::memory::space;
use crate::processes;
use crate::task::{self, account};
use crate::trace;

const PAGE: u64 = 4096;
const STATES: [&str; 5] = ["ready", "running", "blocked", "dead", "stopped"];
const LETTERS: [u8; 5] = *b"RRSZT";

pub const FILES: [&[u8]; 27] = [
    b"auxv",
    b"cgroup",
    b"cmdline",
    b"comm",
    b"ctl",
    b"cwd",
    b"exe",
    b"fd",
    b"io",
    b"limits",
    b"maps",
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
    tmpfs /tmp tmpfs rw,nosuid,nodev 0 0\n";
pub const MOUNTS_WITH_NUMBERS: &str = "15 1 8:1 / / rw,relatime - ext2 /dev/sda2 rw\n\
    16 15 0:15 / /proc rw,nosuid,nodev,noexec,relatime - proc proc rw\n\
    17 15 0:16 / /dev rw,nosuid - devtmpfs devtmpfs rw,mode=755\n\
    18 17 0:17 / /dev/shm rw,nosuid,nodev - tmpfs tmpfs rw\n\
    19 15 0:18 / /tmp rw,nosuid,nodev - tmpfs tmpfs rw\n";

pub fn has(file: &[u8]) -> bool {
    FILES.contains(&file) || file.starts_with(b"mem/")
}

fn number(digits: &[u8]) -> Option<c_int> {
    let is_number = digits.first()? != &b'0' && digits.iter().all(u8::is_ascii_digit);
    core::str::from_utf8(digits).ok().filter(|_| is_number)?.parse().ok()
}

/// `self/task/7/stat` is the same as `self/stat`: the threads of a program share these files.
pub fn split(below_proc: &[u8]) -> Option<(c_int, &[u8])> {
    let slash = below_proc.iter().position(|&byte| byte == b'/')?;
    let (process, file) = (&below_proc[..slash], &below_proc[slash + 1..]);
    if process != b"self" {
        return number(process).zip(Some(file).filter(|file| !file.is_empty()));
    }
    let of_thread = file.strip_prefix(b"task/").and_then(|rest| {
        let slash = rest.iter().position(|&byte| byte == b'/')?;
        rest.get(slash + 1..).filter(|file| !file.is_empty())
    });
    Some((task::id(), of_thread.unwrap_or(file))).filter(|(_, file)| !file.is_empty())
}

pub struct Process {
    id: c_int,
    state: usize,
    waits_in: u64,
    program: *mut app_t,
}

/// # Safety
/// `text` is null or a C string that stays while it is printed.
unsafe fn shown<'a>(text: *const core::ffi::c_char) -> Text<'a> {
    // SAFETY: passed on to the caller.
    Text(if text.is_null() { b"" } else { unsafe { CStr::from_ptr(text) }.to_bytes() })
}

pub struct Usage {
    pub resident: u64,
    pub heap_bytes: u64,
}

pub fn sizes(out: &mut impl Write, usage: &Usage) -> fmt::Result {
    let (resident, heap) = (usage.resident, usage.heap_bytes / PAGE);
    writeln!(out, "{} {resident} 0 0 0 {heap} 0", resident + heap)
}

pub fn working_set(out: &mut impl Write, id: c_int, pages: &vmm_wss_t) -> fmt::Result {
    let vmm_wss_t { resident, referenced, dirty, writable } = pages;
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

pub fn registers(out: &mut impl Write, registers: Option<&registers>) -> fmt::Result {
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

impl Process {
    pub fn find(id: c_int) -> Option<Self> {
        let found = account::of_program(id)?;
        let state = usize::try_from(found.state).ok().filter(|&state| state < STATES.len()).unwrap_or(0);
        Some(Self { id, state, waits_in: found.wchan, program: found.proc_.cast() })
    }

    pub fn is_running(&self) -> bool {
        // SAFETY: only looks up the running program.
        self.program == unsafe { app_current() }
    }

    fn pages(&self) -> vmm_wss_t {
        // SAFETY: the program stays while its task is there, which `find` saw.
        space::working_set(unsafe { app_cr3(self.program) })
    }

    fn usage(&self) -> Usage {
        // SAFETY: as in `pages`.
        Usage { resident: self.pages().resident, heap_bytes: unsafe { app_heap_bytes(self.program) } }
    }

    fn status(&self, out: &mut Window) -> fmt::Result {
        let program = self.program;
        // SAFETY: as in `pages`.
        let (title, heap, regions, promises) = unsafe {
            let promises = (app_is_pledged(program) != 0).then(|| app_promises(program));
            (shown(app_title(program)), app_heap_bytes(program), app_vma_count(program), promises)
        };
        writeln!(out, "Name:\t{title}\nPid:\t{}\nState:\t{}", self.id, STATES[self.state])?;
        writeln!(out, "HeapKB:\t{}\nMmapRegions:\t{regions}", heap / 1024)?;
        let Some(promises) = promises else { return writeln!(out, "Pledge:\t(unrestricted)") };
        let mut names = [0; 64];
        // SAFETY: the room is as large as the size passed with it.
        let len = unsafe { app_pledge_format(promises, names.as_mut_ptr().cast(), names.len() as c_int) };
        let names = &names[..usize::try_from(len).unwrap_or(0).min(names.len())];
        writeln!(out, "Pledge:\t{}", Text(if names.is_empty() { b"(none)" } else { names }))
    }

    fn statistics(&self, out: &mut Window) -> fmt::Result {
        let program = self.program;
        let (mut minor, mut major) = (0, 0);
        // SAFETY: as in `pages`.
        let (task, title, parent, group, session) = unsafe {
            app_faults(program, &raw mut minor, &raw mut major);
            let task = app_task(program).cast::<task::Task>().as_ref();
            (task, shown(app_title(program)), app_ppid(program), app_pgid_of(program), app_sid_of(program))
        };
        let (user_ms, system_ms, nice) = task.map_or((0, 0, 0), |task| (task.utime_ms, task.stime_ms, task.nice));
        let (id, state, faults, usage) = (self.id, self.state, [minor, major], self.usage());
        let of = Statistics { id, title, state, parent, group, session, faults, user_ms, system_ms, nice, usage };
        statistics(out, &of)
    }

    fn transfers(&self, out: &mut Window) -> fmt::Result {
        let (mut read, mut written) = (0, 0);
        // SAFETY: as in `pages`.
        unsafe { app_io_counts(self.program, &raw mut read, &raw mut written) };
        transfers(out, read, written)
    }

    fn registers(&self, out: &mut Window) -> fmt::Result {
        // SAFETY: as in `pages`. The frame is on the kernel stack of that task.
        registers(out, unsafe {
            app_task(self.program).cast::<task::Task>().as_ref().and_then(|task| task.uframe.as_ref())
        })
    }

    fn steps(&self, out: &mut Window) -> fmt::Result {
        let mut taken = [0; 64];
        // SAFETY: as in `pages`, and the room is as large as the size passed with it.
        let count = unsafe { app_sstep_get(self.program, taken.as_mut_ptr(), taken.len() as c_int) };
        steps(out, &taken[..usize::try_from(count).unwrap_or(0).min(taken.len())])
    }

    fn command(&self, out: &mut Window) -> fmt::Result {
        // SAFETY: as in `pages`.
        let (title, argument) = unsafe { (shown(app_title(self.program)), shown(app_arg(self.program))) };
        let space = if argument.0.is_empty() { "" } else { " " };
        writeln!(out, "{title}{space}{argument}")
    }

    fn print_with(
        &self,
        out: &mut Window,
        format: unsafe extern "C" fn(*mut app_t, *mut i8, c_int) -> c_int,
    ) -> fmt::Result {
        // SAFETY: as in `pages`, and the window passes room of the size that it says.
        out.add_from_c(|room, size| unsafe { format(self.program, room, size) })
    }

    fn print_own(&self, out: &mut Window, print: fn(processes::Process, &mut Window) -> fmt::Result) -> fmt::Result {
        processes::Process::of(self.program.cast()).map_or(Ok(()), |process| print(process, out))
    }

    pub fn print(&self, file: &[u8], out: &mut Window) -> fmt::Result {
        let program = self.program;
        match file {
            b"status" => self.status(out),
            b"stat" => self.statistics(out),
            b"io" => self.transfers(out),
            b"statm" => sizes(out, &self.usage()),
            b"wchan" => writeln!(out, "{}", WaitsIn(self.waits_in, "0")),
            // SAFETY: as in `pages`.
            b"cwd" => writeln!(out, "{}", unsafe { shown(app_cwd_str(program)) }),
            // SAFETY: as in `pages`.
            b"exe" => writeln!(out, "{}", unsafe { shown(app_exe_str(program)) }),
            b"root" => writeln!(out, "/"),
            b"mountinfo" => out.write_str(MOUNTS_WITH_NUMBERS),
            b"mounts" => out.write_str(MOUNTS),
            b"cgroup" => writeln!(out, "0::/"),
            b"wss" => working_set(out, self.id, &self.pages()),
            // SAFETY: as in `pages`.
            b"oom_score" => writeln!(out, "{}", unsafe { app_oom_score_of(program) }.max(0)),
            // SAFETY: as in `pages`.
            b"oom_score_adj" => writeln!(out, "{}", unsafe { app_oom_adj_get(program) }),
            b"strace" => trace::print_calls(self.id, out),
            b"regs" => self.registers(out),
            b"sstrace" => self.steps(out),
            b"maps" => self.print_own(out, mappings::print_maps),
            // SAFETY: as in `pages`.
            b"comm" => writeln!(out, "{}", unsafe { shown(app_title(program)) }),
            b"limits" => self.print_with(out, app_format_limits),
            b"auxv" => self.print_with(out, app_format_auxv),
            b"smaps" => self.print_own(out, mappings::print_usage),
            b"pagemap" => self.print_own(out, mappings::print_pages),
            b"fd" => self.print_with(out, app_format_fds),
            b"cmdline" => self.command(out),
            _ => {
                let wanted = file.strip_prefix(b"mem/").unwrap_or_default();
                // SAFETY: as in `pages`.
                let root = unsafe { app_cr3(program) };
                memory(out, wanted, |address| space::user_byte(root, address))
            }
        }
    }

    pub fn control(&self, command: &[u8]) -> Option<()> {
        let program = self.program;
        // SAFETY: as in `pages`.
        unsafe {
            match command {
                b"kill" => app_request_kill(program),
                b"stop" => task_stop(app_task(program).cast()),
                b"cont" => task_cont(app_task(program).cast()),
                b"trace" => app_set_traced(program, 1),
                b"untrace" => app_set_traced(program, 0),
                b"clearref" => space::clear_accessed(app_cr3(program)),
                _ => return None,
            }
        }
        Some(())
    }

    pub fn set_oom_adjustment(&self, text: &[u8]) {
        let (sign, digits) = text.strip_prefix(b"-").map_or((1, text), |digits| (-1, digits));
        let digits = digits.iter().take_while(|byte| byte.is_ascii_digit());
        let value = digits.fold(0i32, |value, digit| value.saturating_mul(10).saturating_add(i32::from(digit - b'0')));
        // SAFETY: as in `pages`.
        unsafe { app_oom_adj_set(self.program, sign * value) };
    }
}
