mod hardware;
mod kernel;
mod process;
#[cfg(test)]
mod tests;
pub mod window;

use core::fmt::{self, Write};

use process::Process;
use window::Window;

use super::{Entry, Error, FileSystem, Kind, Path, Result, Status, binds};
use crate::bindings::{app_current, app_oom_kill, app_sigfd_read, app_sigfd_ready, app_title, clip_get, clip_set};
use crate::bindings::{fw_control, fw_format, net_proc, syscall_histogram_format};
use crate::cpu::{self, interrupt};
use crate::ipc::{board, file_lock, queue, shared_memory, socket, system_v};
use crate::memory::{frames, heap, swap};
use crate::task::{account, new};
use crate::timer::{self, clock_chip};
use crate::{acpi, blobs, bpf, console, log, measure, module, parallel, profile, random, storage, symbols, trace};

const MOST_FROM_A_DEVICE: usize = 4096;
const DEVICES: [&[u8]; 8] = [b"null", b"zero", b"random", b"urandom", b"full", b"clipboard", b"kmsg", b"tty"];
const VERSION: &str = "OS-DEV version 1.0 (x86_64) - a from-scratch kernel\n";

type Print = fn(&mut Window) -> fmt::Result;

const FILES: [(&[u8], Print); 37] = [
    (b"meminfo", |out| kernel::memory(out, frames::bytes_of_ram(), frames::bytes_free())),
    (b"uptime", |out| kernel::uptime(out, timer::ms())),
    (b"cpuinfo", print_cpus),
    (b"acpi", |out| acpi::print_objects(out)),
    (b"version", |out| out.write_str(VERSION)),
    (b"loadavg", |out| kernel::load(out, account::loads(), account::runnable() as u64, account::alive() as u64)),
    (b"stat", print_statistics),
    (b"kasan", print_heap_checks),
    (b"mqueue", |out| queue::print(out)),
    (b"sysvipc", |out| system_v::print(out)),
    (b"unix", |out| socket::print(out)),
    (b"locks", |out| file_lock::print(out)),
    (b"processes", |out| with_tasks(|tasks| kernel::processes(out, tasks))),
    (b"partitions", |out| storage::list::print_all(out)),
    (b"diskstats", |out| kernel::disks(out, storage::uses())),
    (b"modules", |out| module::print(out)),
    (b"filesystems", |out| out.write_str("nodev\tprocfs\nnodev\tdevfs\n      \tfat32\n")),
    (b"mounts", |out| out.write_str(process::MOUNTS)),
    (b"interrupts", |out| kernel::interrupts(out, interrupt::count_of_line)),
    (b"kmsg", print_log),
    (b"sched", print_schedule),
    (b"kallsyms", |out| symbols::print_all(out)),
    // SAFETY: the window passes room of the size that it says.
    (b"net", |out| out.add_from_c(|room, size| unsafe { net_proc(room, size) })),
    (b"fsevents", |out| trace::print_changes(out)),
    (b"profile", |out| profile::print(out)),
    (b"ipc", |out| board::print_mailboxes(out)),
    (b"binds", |out| binds::print(out)),
    (b"bcache", |out| storage::cache::print(out)),
    (b"measure", |out| measure::print(out)),
    (b"cas", |out| blobs::print(out)),
    // SAFETY: as above.
    (b"fw", |out| out.add_from_c(|room, size| unsafe { fw_format(room, size) })),
    (b"notify", |out| board::print_flags(out)),
    (b"swaps", |out| swap::print(out)),
    (b"shm", |out| shared_memory::print(out)),
    (b"events", |out| board::print_counters(out)),
    (b"bpf", |out| bpf::print(out)),
    // SAFETY: as above.
    (b"syscalls", |out| out.add_from_c(|room, size| unsafe { syscall_histogram_format(room, size) })),
];

pub struct System;

pub static SYSTEM: System = System;

enum Node<'a> {
    Directory,
    Link(&'static [u8]),
    Device { number: u64 },
    Kernel(Print),
    Hardware(&'a [u8]),
    Process(i32, &'a [u8]),
}

fn with_tasks(print: impl FnOnce(&[kernel::Task]) -> fmt::Result) -> fmt::Result {
    let tasks = account::snapshot().ok_or(fmt::Error)?;
    let mut shown = alloc::vec::Vec::new();
    shown.try_reserve_exact(tasks.len()).map_err(|_| fmt::Error)?;
    shown.extend(tasks.iter().map(|task| {
        // SAFETY: a program stays while its task is there, and its title is a C string.
        let title = (!task.proc_.is_null()).then(|| unsafe { core::ffi::CStr::from_ptr(app_title(task.proc_.cast())) });
        kernel::Task {
            id: task.id,
            state: task.state,
            title,
            run_ms: task.run_ms,
            wait_ms: task.rq_wait_ms,
            switches: task.nswitch,
            nice: task.nice,
            policy: task.policy,
            priority: task.rt_priority,
            waits_in: task.wchan,
        }
    }));
    print(&shown)
}

fn print_cpus(out: &mut Window) -> fmt::Result {
    kernel::cpus(out, cpu::count(), Some(parallel::test_result()), |leaf| {
        let answer = core::arch::x86_64::__cpuid(leaf);
        [answer.eax, answer.ebx, answer.ecx, answer.edx]
    })
}

fn print_statistics(out: &mut Window) -> fmt::Result {
    let uptime_ms = timer::ms();
    let mut cpus = [kernel::Times::default(); cpu::MOST_CPUS];
    let cpus = &mut cpus[..cpu::count()];
    for (index, times) in cpus.iter_mut().enumerate() {
        let (user_ms, system_ms, idle_ms) = account::times_of(index);
        *times = kernel::Times { user_ms, system_ms, idle_ms: idle_ms.min(uptime_ms) };
    }
    let totals = kernel::Totals {
        uptime_ms,
        now: clock_chip::seconds().into(),
        switches: account::switches(),
        tasks_made: new::count_made(),
        running: account::runnable() as u64,
        blocked: account::blocked() as u64,
        cpus: cpu::count(),
    };
    kernel::statistics(out, cpus, &totals)
}

fn print_schedule(out: &mut Window) -> fmt::Result {
    let memory = (frames::bytes_of_ram(), frames::bytes_free());
    let count = account::alive() as u64;
    with_tasks(|tasks| kernel::schedule(out, tasks, count, timer::ms(), account::all_idle_ms(), memory))
}

fn print_heap_checks(out: &mut Window) -> fmt::Result {
    let (overflows, checks) = heap::overflows_and_checks();
    writeln!(out, "redzone_checks:   {checks}\noverflows_caught: {overflows}")
}

fn print_log(out: &mut Window) -> fmt::Result {
    console::recent(usize::MAX).try_for_each(|byte| out.add(&[byte]))
}

fn without_last_slash(path: &[u8]) -> &[u8] {
    path.strip_suffix(b"/").unwrap_or(path)
}

pub fn owns(path: &[u8]) -> bool {
    [&b"/proc"[..], b"/dev", b"/sys"]
        .iter()
        .any(|directory| path.strip_prefix(*directory).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/")))
}

fn find(path: &[u8]) -> Option<Node<'_>> {
    let directory = without_last_slash(path);
    if matches!(directory, b"/proc" | b"/dev" | b"/dev/shm" | b"/dev/dri") || hardware::is_directory(directory) {
        return Some(Node::Directory);
    }
    if let Some(name) = path.strip_prefix(b"/proc/") {
        if let Some((_, print)) = FILES.iter().find(|(known, _)| *known == name) {
            return Some(Node::Kernel(*print));
        }
        if let Some((id, file)) = process::split(name).filter(|(_, file)| process::has(file)) {
            return Some(Node::Process(id, file));
        }
    }
    if let Some(name) = path.strip_prefix(b"/dev/") {
        let number = hardware::device_number(name);
        return (number.is_some() || DEVICES.contains(&name)).then(|| Node::Device { number: number.unwrap_or(0) });
    }
    if let Some(target) = hardware::link(path) {
        return Some(Node::Link(target));
    }
    hardware::has(path).then_some(Node::Hardware(path))
}

fn print_clipboard(out: &mut Window) -> fmt::Result {
    // SAFETY: the window passes room of the size that it says.
    out.add_from_c(|room, size| unsafe { clip_get(room, size) })
}

fn read_device(name: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
    let most = out.len().min(MOST_FROM_A_DEVICE);
    match name {
        b"null" => Some(0),
        b"zero" | b"full" => {
            out[..most].fill(0);
            Some(most)
        }
        b"random" | b"urandom" => {
            random::fill(&mut out[..most]);
            Some(most)
        }
        b"clipboard" => Some(Window::fill(offset, out, print_clipboard)),
        b"kmsg" => Some(Window::fill(offset, out, print_log)),
        _ => None,
    }
}

fn first_word(data: &[u8]) -> &[u8] {
    data.split(|&byte| matches!(byte, 0 | b'\n' | b' ')).next().unwrap_or_default()
}

fn answer_key(key: Option<&u8>) {
    match key {
        Some(b'f') => {
            log!("[sysrq] manual OOM kill requested");
            // SAFETY: has no conditions. It picks the program itself.
            unsafe { app_oom_kill() };
        }
        Some(b'm') => {
            let (total, free) = (frames::bytes_of_ram() / 1024, frames::bytes_free() / 1024);
            log!("[sysrq] MemTotal: {total} kB  MemFree: {free} kB");
        }
        _ => log!("[sysrq] HELP: f=oom-kill m=show-memory h=help"),
    }
}

fn write_kernel(name: &[u8], data: &[u8]) -> Option<()> {
    match name {
        b"profile" => profile::control(first_word(data)),
        b"fw" => {
            let line = data.split(|&byte| matches!(byte, 0 | b'\n')).next().unwrap_or_default();
            let line = Path::new(&[line]).ok()?;
            // SAFETY: the line is a C string of that length.
            unsafe { fw_control(line.as_c().as_ptr(), line.bytes().len() as i32) };
        }
        b"sysrq-trigger" => answer_key(data.first()),
        _ => {
            let (id, file) = process::split(name)?;
            let process = Process::find(id)?;
            match file {
                b"ctl" => process.control(first_word(data))?,
                b"oom_score_adj" => process.set_oom_adjustment(data),
                _ => return None,
            }
        }
    }
    Some(())
}

fn write_device(name: &[u8], data: &[u8]) -> Option<()> {
    match name {
        b"null" | b"zero" => {}
        // SAFETY: the pointer and the length are those of the data.
        b"clipboard" => unsafe { clip_set(data.as_ptr().cast(), data.len() as i32) },
        b"kmsg" => console::add_to_log(data),
        _ => return None,
    }
    Some(())
}

fn read_signals(process: &Process, out: &mut [u8]) -> Option<usize> {
    if !process.is_running() {
        return None;
    }
    // SAFETY: the running program reads its own signals, and `out` is as large as the size passed with it.
    usize::try_from(unsafe { app_sigfd_read(app_current(), out.as_mut_ptr().cast(), out.len() as i32) }).ok()
}

impl FileSystem for System {
    fn read(&self, path: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        if out.is_empty() {
            return Err(Error::Failed);
        }
        let len = match find(path.bytes()).ok_or(Error::Failed)? {
            Node::Kernel(print) => Some(Window::fill(offset, out, print)),
            Node::Hardware(path) => Some(Window::fill(offset, out, |out| hardware::print(path, out))),
            Node::Device { .. } => read_device(&path.bytes()[b"/dev/".len()..], offset, out),
            Node::Process(id, file) => Process::find(id).and_then(|process| match file {
                b"sigfd" => read_signals(&process, out),
                b"ctl" => None,
                _ => Some(Window::fill(offset, out, |out| process.print(file, out))),
            }),
            Node::Directory | Node::Link(_) => None,
        };
        len.ok_or(Error::Failed)
    }

    fn status(&self, path: &Path, _: bool) -> Result<Status> {
        Ok(match find(path.bytes()).ok_or(Error::Failed)? {
            Node::Directory => Status::new(Kind::Directory, 0o755),
            Node::Link(target) => Status { size: target.len() as u64, ..Status::new(Kind::Link, 0o777) },
            Node::Device { number } => Status { device: number, ..Status::new(Kind::Device, 0o666) },
            Node::Kernel(_) | Node::Hardware(_) | Node::Process(..) => Status::new(Kind::File, 0o444),
        })
    }

    fn read_link(&self, path: &Path, out: &mut [u8]) -> Result<usize> {
        let Some(Node::Link(target)) = find(path.bytes()) else { return Err(Error::Failed) };
        Ok(super::memory::part_of(target, 0, out))
    }

    fn list(&self, path: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        let mut names = [None; FILES.len()];
        let mut add = |names_there: &mut dyn Iterator<Item = &'static [u8]>| {
            names.iter_mut().zip(names_there).for_each(|(place, name)| *place = Some(name));
        };
        match without_last_slash(path.bytes()) {
            b"/proc" => add(&mut FILES.iter().map(|(name, _)| *name)),
            b"/dev" => add(&mut hardware::has_graphics().then_some(&b"dri"[..]).into_iter().chain(DEVICES)),
            b"/dev/dri" => add(&mut hardware::has_graphics().then_some(hardware::GRAPHICS_NODE).into_iter()),
            _ => {}
        }
        names.iter().map_while(|name| *name).all(|name| show(&Entry::new(name, 0)));
        Ok(())
    }

    fn write(&self, path: &Path, data: &[u8]) -> Result<usize> {
        let path = path.bytes();
        let done = match path.strip_prefix(b"/dev/") {
            Some(name) => write_device(name, data),
            None => path.strip_prefix(b"/proc/").and_then(|name| write_kernel(name, data)),
        };
        done.map(|()| data.len()).ok_or(Error::Failed)
    }

    fn is_ready(&self, path: &Path) -> bool {
        // SAFETY: only looks at the running program.
        path.bytes() != b"/proc/self/sigfd" || unsafe { app_sigfd_ready(app_current()) } != 0
    }
}
