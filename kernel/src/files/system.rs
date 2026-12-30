mod class;
mod disks;
pub mod hardware;
mod kernel;
mod linux;
mod networks;
mod process;
mod processors;
#[cfg(test)]
mod tests;
mod tree;
mod usb;
pub mod window;

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::{String, ToString};
use core::fmt::{self, Write};
use core::iter;

use process::Process;
use window::Window;

use crate::processes::trace::{read_memory, write_memory};
use crate::processes::{self, memory_use, names};
use crate::signals;
use crate::start::{next, trial};

use super::records::{BLOCKS, DEVICE, FILE, LINK};
use super::volumes::{device_number, major_and_minor};
use super::{Entry, Error, FileSystem, Kind, Path, Result, Status, binds, shared_pages};
use crate::audio;
use crate::camera;
use crate::console::last_log;
use crate::cpu::{self, interrupt};
use crate::descriptors;
use crate::guests;
use crate::input;
use crate::ipc::{board, file_lock, queue, shared_memory, socket, system_v};
use crate::lock::Lock;
use crate::memory::{frames, heap, swap};
use crate::native_calls;
use crate::storage::blocks::{self, Region};
use crate::storage::loops;
use crate::storage::mount;
use crate::task::{account, new};
use crate::text::Hex;
use crate::timer::{self, clock_chip};
use crate::usb::xhci;
use crate::{
    acpi, blobs, bpf, cards, console, display, log, measure, module, net, parallel, profile, random, storage, symbols,
    trace, wifi,
};

const LINKS: [(&[u8], &[u8]); 4] = [
    (b"/dev/fd", b"/proc/self/fd"),
    (b"/dev/stdin", b"/proc/self/fd/0"),
    (b"/dev/stdout", b"/proc/self/fd/1"),
    (b"/dev/stderr", b"/proc/self/fd/2"),
];
const DEVICES: [&[u8]; 10] =
    [b"null", b"zero", b"random", b"urandom", b"full", b"clipboard", b"kmsg", b"tty", b"ptmx", b"loop-control"];
const VERSION: &str = "OS-DEV version 1.0 (x86_64) - a from-scratch kernel\n";

type Print = fn(&mut Window) -> fmt::Result;

const FILES: [(&[u8], Print); 54] = [
    (b"sys/kernel/hostname", |out| writeln!(out, "{}", kernel::Text(&crate::linux_calls::host_name()))),
    (b"cmdline", |out| print_command_line(out, &next::command_line(b""))),
    (b"needs_check", |out| mount::print_to_check(out)),
    (b"trial", |out| writeln!(out, "{}", trial::seconds_left().unwrap_or(0))),
    (b"meminfo", |out| kernel::memory(out, frames::bytes_of_ram(), frames::bytes_free(), shared_pages::bytes())),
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
    (b"locks", |out| if process::is_asked_by_linux() { linux::locks(out) } else { file_lock::print(out) }),
    (b"processes", |out| with_tasks(|tasks| kernel::processes(out, tasks))),
    (b"partitions", |out| {
        if process::is_asked_by_linux() { storage::names::print_for_linux(out) } else { storage::list::print_all(out) }
    }),
    (b"diskstats", |out| kernel::disks(out, storage::uses())),
    (b"modules", |out| module::print(out)),
    (b"filesystems", |out| {
        const FOR_LINUX: &str =
            "nodev\tproc\nnodev\tsysfs\nnodev\ttmpfs\nnodev\tdevtmpfs\n\text2\n\text3\n\text4\n\tvfat\n\tiso9660\n";
        const USUAL: &str = "nodev\tprocfs\nnodev\tdevfs\n      \tfat32\n";
        out.write_str(if process::is_asked_by_linux() { FOR_LINUX } else { USUAL })
    }),
    (b"mounts", |out| process::print_all_mounts(out)),
    (b"interrupts", |out| kernel::interrupts(out, interrupt::count_of_line)),
    (b"kmsg", print_log),
    (b"last_log", |out| out.add(last_log::of_the_kernel_before())),
    (b"sched", print_schedule),
    (b"kallsyms", |out| symbols::print_all(out)),
    (b"net", |out| net::print(out)),
    (b"net/dev", |out| cards::print_traffic(out)),
    (b"net/tcp", |out| net::print_connections(out, false)),
    (b"net/tcp6", |out| net::print_connections(out, true)),
    (b"net/if_inet6", |out| writeln!(out, "{:032x} 01 80 10 80 {:>8}", 1, "lo")),
    (b"net/route", |out| net::print_routes(out)),
    (b"sys/kernel/random/boot_id", print_boot_id),
    (b"sys/net/core/somaxconn", |out| writeln!(out, "{}", net::MOST_NOT_ACCEPTED)),
    (b"sys/vm/drop_caches", |out| writeln!(out, "0")),
    (b"fsevents", |out| trace::print_changes(out)),
    (b"profile", |out| profile::print(out)),
    (b"screen", |out| display::print_screen(out)),
    (b"wifi", |out| wifi::print(out)),
    (b"volume", |out| audio::volume::print(out)),
    (b"ipc", |out| board::print_mailboxes(out)),
    (b"binds", |out| binds::print(out)),
    (b"bcache", |out| storage::cache::print(out)),
    (b"measure", |out| measure::print(out)),
    (b"cas", |out| blobs::print(out)),
    (b"fw", |out| net::filter::print(out)),
    (b"notify", |out| board::print_flags(out)),
    (b"swaps", print_swaps),
    (b"shm", |out| shared_memory::print(out)),
    (b"events", |out| board::print_counters(out)),
    (b"bpf", |out| bpf::print(out)),
    // SAFETY: the window passes room of the size that it says.
    (b"syscalls", |out| native_calls::print_counts(out)),
    (b"linuxcalls", |out| crate::linux_calls::record::print_totals(out)),
];

pub struct System;

pub static SYSTEM: System = System;

enum Node<'a> {
    Directory,
    Link(Cow<'static, [u8]>),
    Device { number: u64 },
    Disk { region: Region },
    Kernel(Print),
    Hardware(&'a [u8]),
    Tree { path: &'a [u8], is_setting: bool },
    Process(i32, &'a [u8]),
}

fn with_tasks(print: impl FnOnce(&[kernel::Task]) -> fmt::Result) -> fmt::Result {
    let tasks = account::snapshot().ok_or(fmt::Error)?;
    let mut shown = alloc::vec::Vec::new();
    shown.try_reserve_exact(tasks.len()).map_err(|_| fmt::Error)?;
    shown.extend(tasks.iter().map(|task| {
        let title = processes::Process::of(task.proc_.cast()).map(|process| names(process).title.get());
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
    if process::is_asked_by_linux() {
        return linux::processors(out, |leaf| {
            let answer = core::arch::x86_64::__cpuid(leaf);
            [answer.eax, answer.ebx, answer.ecx, answer.edx]
        });
    }
    kernel::cpus(out, cpu::count(), Some(parallel::test_result()), |leaf| {
        let answer = core::arch::x86_64::__cpuid(leaf);
        [answer.eax, answer.ebx, answer.ecx, answer.edx]
    })
}

fn print_swaps(out: &mut Window) -> fmt::Result {
    if process::is_asked_by_linux() {
        return writeln!(out, "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority");
    }
    swap::print(out)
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

fn print_boot_id(out: &mut Window) -> fmt::Result {
    static ID: Lock<Option<[u8; 16]>> = Lock::new(None);
    let id = *ID.lock().get_or_insert_with(|| {
        let mut id = [0; 16];
        random::fill(&mut id);
        (id[6], id[8]) = (id[6] & 0x0F | 0x40, id[8] & 0x3F | 0x80);
        id
    });
    let [a, b, c, d, e] = [&id[..4], &id[4..6], &id[6..8], &id[8..10], &id[10..]].map(Hex);
    writeln!(out, "{a}-{b}-{c}-{d}-{e}")
}

fn process_with_threads(directory: &[u8]) -> Option<processes::Process> {
    let whose = directory.strip_prefix(b"/proc/")?.strip_suffix(b"/task")?;
    let digits = || core::str::from_utf8(whose).ok()?.parse().ok();
    if whose == b"self" { processes::Process::current() } else { processes::Process::find(digits()?) }
}

fn is_process(directory: &[u8]) -> bool {
    directory
        .strip_prefix(b"/proc/")
        .and_then(process::of_directory)
        .is_some_and(|id| process::Process::find(id).is_some())
}

fn list_processes(show: &mut dyn FnMut(&Entry) -> bool) -> bool {
    let ids = processes::Process::alive().map(processes::Process::id);
    let mut ids = ids.map(|id| show(&Entry { is_directory: true, ..Entry::new(id.to_string().as_bytes(), 0) }));
    ids.all(|goes_on| goes_on) && show(&Entry { is_directory: true, ..Entry::new(b"self", 0) })
}

fn is_thread(directory: &[u8]) -> bool {
    let Some(slash) = directory.iter().rposition(|&byte| byte == b'/') else { return false };
    let id: Option<i32> = core::str::from_utf8(&directory[slash + 1..]).ok().and_then(|digits| digits.parse().ok());
    let process = process_with_threads(&directory[..slash]);
    process
        .zip(id)
        .is_some_and(|(process, id)| process.with_tasks(|mut tasks| Iterator::any(&mut tasks, |task| task.id == id)))
}

fn without_last_slash(path: &[u8]) -> &[u8] {
    path.strip_suffix(b"/").unwrap_or(path)
}

pub fn owns(path: &[u8]) -> bool {
    [&b"/proc"[..], b"/dev", b"/sys"]
        .iter()
        .any(|directory| path.strip_prefix(*directory).is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/")))
}

/// Any program can read this, and the key opens the console of the network.
fn print_command_line(out: &mut dyn Write, line: &[u8]) -> fmt::Result {
    for (index, word) in line.split(|&byte| byte == b' ').enumerate() {
        let word = if word.starts_with(b"netkey=") { b"netkey=hidden" } else { word };
        write!(out, "{}{}", if index > 0 { " " } else { "" }, word.escape_ascii())?;
    }
    writeln!(out)
}

fn find(path: &[u8]) -> Option<Node<'_>> {
    let directory = without_last_slash(path);
    if matches!(directory, b"/proc" | b"/dev" | b"/dev/shm" | b"/dev/dri" | b"/dev/bus" | b"/dev/bus/usb")
        || directory == b"/dev/bus/usb/001"
        || directory == b"/dev/snd" && audio::is_there()
        || hardware::is_directory(directory)
        || is_process(directory)
        || process_with_threads(directory).is_some()
        || is_thread(directory)
    {
        return Some(Node::Directory);
    }
    if let Some(name) = path.strip_prefix(b"/proc/") {
        if let Some((_, print)) = FILES.iter().find(|(known, _)| *known == name) {
            return Some(Node::Kernel(*print));
        }
        if process::with_descriptors(name).is_some() {
            return Some(Node::Directory);
        }
        if let Some((id, file)) = process::split(name).filter(|&(id, file)| process::has(file) && process::is_there(id))
        {
            return Some(Node::Process(id, file));
        }
    }
    if let Some((_, target)) = LINKS.iter().find(|(name, _)| *name == directory) {
        return Some(Node::Link(Cow::Borrowed(*target)));
    }
    if let Some(name) = path.strip_prefix(b"/dev/") {
        if let Some(region) = blocks::find(name) {
            return Some(Node::Disk { region });
        }
        let number = hardware::device_number(name);
        return (number.is_some() || DEVICES.contains(&name)).then(|| Node::Device { number: number.unwrap_or(0) });
    }
    if let Some(target) = hardware::link(path) {
        return Some(Node::Link(Cow::Borrowed(target)));
    }
    if hardware::has(path) {
        return Some(Node::Hardware(path));
    }
    tree::find(path).map(|kind| match kind {
        tree::Kind::Directory => Node::Directory,
        tree::Kind::File => Node::Tree { path, is_setting: false },
        tree::Kind::Setting => Node::Tree { path, is_setting: true },
        tree::Kind::Link(target) => Node::Link(Cow::Owned(target.into_bytes())),
    })
}

pub fn name_of_device(is_disk: bool, number: u64) -> Option<Path> {
    const PROGRAM_SIDES: u32 = 136;
    let [major, minor] = major_and_minor(number);
    if is_disk {
        let images = loops::NAMES.iter().map(|name| name.to_string_lossy().into_owned());
        let parts =
            |disk: storage::names::Named| iter::once(disk.name).chain(disk.parts.into_iter().map(|part| part.name));
        let mut all = storage::names::all().into_iter().flat_map(parts).chain(images);
        let name =
            all.find(|name| blocks::find(name.as_bytes()).is_some_and(|region| region.number == (major, minor)))?;
        return Path::new(&[b"/dev/", name.as_bytes()]).ok();
    }
    if major == PROGRAM_SIDES {
        return Path::new(&[b"/dev/pts/", format!("{minor}").as_bytes()]).ok();
    }
    let others =
        [&b"dri/renderD128"[..], b"dsp", b"kvm", b"video0", b"snd/controlC0", b"snd/pcmC0D0p", b"snd/pcmC0D0c"];
    let mut all = DEVICES.into_iter().chain(others);
    Path::new(&[b"/dev/", all.find(|name| hardware::device_number(name) == Some(number))?]).ok()
}

fn print_clipboard(out: &mut Window) -> fmt::Result {
    let mut text = [0; crate::window::MOST_IN_CLIPBOARD];
    let len = crate::window::read_clipboard(&mut text);
    out.add(&text[..len])
}

fn read_newest_log(out: &mut [u8]) -> usize {
    let newest = console::recent(out.len().saturating_sub(1));
    let len = out.iter_mut().zip(newest).map(|(place, byte)| *place = byte).count();
    out[len..].iter_mut().take(1).for_each(|end| *end = 0);
    len
}

/// `dmesg` expects one record from each read, and nothing after the last one.
fn read_log_record(offset: u64, out: &mut [u8]) -> Option<usize> {
    const INFORMATION: u32 = 6;
    const NS_PER_US: u64 = 1000;
    let mut start = 0;
    for (number, (ns, line)) in console::recent_lines().enumerate() {
        let head = format!("{INFORMATION},{number},{},-;", ns / NS_PER_US);
        let mut record = head.bytes().chain(line).chain(*b"\n");
        if start >= offset {
            return Some(out.iter_mut().zip(record).map(|(place, byte)| *place = byte).count());
        }
        start += record.by_ref().count() as u64;
    }
    Some(0)
}

fn read_device(name: &[u8], offset: u64, out: &mut [u8]) -> Option<usize> {
    match name {
        b"null" => Some(0),
        b"zero" | b"full" => {
            out.fill(0);
            Some(out.len())
        }
        b"random" | b"urandom" => {
            random::fill(out);
            Some(out.len())
        }
        b"clipboard" => Some(Window::fill(offset, out, print_clipboard)),
        b"kmsg" => read_log_record(offset, out),
        _ => None,
    }
}

fn first_word(data: &[u8]) -> &[u8] {
    data.split(|&byte| matches!(byte, 0 | b'\n' | b' ')).next().unwrap_or_default()
}

fn answer_key(key: Option<&u8>) {
    match key {
        Some(b'c') => panic!("[sysrq] a crash was asked for"),
        Some(b'f') => {
            log!("[sysrq] manual OOM kill requested");
            memory_use::end_the_largest();
        }
        Some(b'm') => {
            let (total, free) = (frames::bytes_of_ram() / 1024, frames::bytes_free() / 1024);
            log!("[sysrq] MemTotal: {total} kB  MemFree: {free} kB");
        }
        _ => log!("[sysrq] HELP: c=crash f=oom-kill m=show-memory h=help"),
    }
}

fn takes_data(name: &[u8]) -> bool {
    const OF_KERNEL: [&[u8]; 8] =
        [b"profile", b"fw", b"sysrq-trigger", b"trial", b"wifi", b"volume", b"screen", b"sys/vm/drop_caches"];
    let is_of_process = || process::split(name).is_some_and(|(_, file)| matches!(file, b"ctl" | b"oom_score_adj"));
    OF_KERNEL.contains(&name) || is_of_process()
}

fn write_kernel(name: &[u8], data: &[u8]) -> Option<()> {
    match name {
        b"profile" => profile::control(first_word(data)),
        b"fw" => {
            let line = data.split(|&byte| matches!(byte, 0 | b'\n')).next().unwrap_or_default();
            net::filter::control(line);
        }
        b"sysrq-trigger" => answer_key(data.first()),
        b"trial" | b"wifi" | b"volume" | b"screen" | b"sys/vm/drop_caches" if data.is_empty() => {}
        b"sys/vm/drop_caches" => match first_word(data) {
            b"1" => storage::drop_caches(true, false),
            b"2" => storage::drop_caches(false, true),
            b"3" => storage::drop_caches(true, true),
            _ => return None,
        },
        b"screen" => data.split(|&byte| byte == b'\n').try_for_each(input::control)?,
        b"wifi" => wifi::ask(data)?,
        b"volume" => audio::volume::ask(first_word(data))?,
        b"trial" => match first_word(data) {
            b"keep" => _ = trial::keep(),
            seconds => trial::restart_in(str::from_utf8(seconds).ok()?.parse().ok()?),
        },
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

fn write_disk(name: &[u8], offset: u64, data: &[u8]) -> Result<usize> {
    match blocks::find(name).and_then(|region| region.write(offset, data)).ok_or(Error::Failed)? {
        0 if !data.is_empty() => Err(Error::Full),
        len => Ok(len),
    }
}

fn write_device(name: &[u8], data: &[u8]) -> Option<()> {
    match name {
        b"null" | b"zero" | b"random" | b"urandom" => {}
        b"full" if data.is_empty() => {}
        b"clipboard" => crate::window::write_clipboard(data),
        b"kmsg" => crate::log!("{}", String::from_utf8_lossy(data.trim_ascii_end())),
        _ => return None,
    }
    Some(())
}

/// The caller's buffer can lie in the memory that is locked meanwhile, so everything goes through a page here.
fn read_memory_of(process: processes::Process, address: u64, out: &mut [u8]) -> Option<usize> {
    let mut part = [0; 4096];
    let mut done = 0;
    while done < out.len() {
        let part = &mut part[..(out.len() - done).min(4096)];
        let len = read_memory(process, address.checked_add(done as u64)?, part);
        out[done..done + len].copy_from_slice(&part[..len]);
        done += len;
        if len < part.len() {
            break;
        }
    }
    (done > 0 || out.is_empty()).then_some(done)
}

fn write_memory_of(path: &[u8], address: u64, data: &[u8]) -> Option<usize> {
    let (id, _) = process::split(path.strip_prefix(b"/proc/")?).filter(|(_, file)| *file == b"mem")?;
    let mut part = [0; 4096];
    let mut done = 0;
    for data in data.chunks(part.len()) {
        let part = &mut part[..data.len()];
        part.copy_from_slice(data);
        let len = write_memory(Process::find(id)?.process(), address.checked_add(done as u64)?, part, true);
        done += len;
        if len < part.len() {
            break;
        }
    }
    (done > 0).then_some(done)
}

fn read_signals(process: &Process, out: &mut [u8]) -> Option<usize> {
    if !process.is_running() {
        return None;
    }
    signals::read_for_descriptor(processes::Process::current()?, out)
}

impl FileSystem for System {
    fn read(&self, path: &Path, offset: u64, out: &mut [u8]) -> Result<usize> {
        if out.is_empty() {
            return Err(Error::Failed);
        }
        let len = match find(path.bytes()).ok_or(Error::Failed)? {
            Node::Kernel(print) => Some(Window::fill(offset, out, print)),
            Node::Hardware(path) => Some(Window::fill(offset, out, |out| hardware::print(path, out))),
            Node::Tree { path, .. } => Some(Window::fill(offset, out, |out| tree::print(path, out))),
            Node::Device { .. } => read_device(&path.bytes()[b"/dev/".len()..], offset, out),
            Node::Process(id, file) => Process::find(id).and_then(|process| match file {
                b"sigfd" => read_signals(&process, out),
                b"ctl" => None,
                b"mem" => read_memory_of(process.process(), offset, out),
                _ => Some(Window::fill(offset, out, |out| process.print(file, out))),
            }),
            Node::Disk { region } => region.read(offset, out),
            Node::Directory | Node::Link(_) => None,
        };
        len.ok_or(Error::Failed)
    }

    fn read_once(&self, path: &Path, out: &mut [u8]) -> Result<usize> {
        let is_log = matches!(path.bytes(), b"/proc/kmsg" | b"/dev/kmsg");
        if is_log { Ok(read_newest_log(out)) } else { self.read(path, 0, out) }
    }

    fn status(&self, path: &Path, follows: bool) -> Result<Status> {
        let behind = if follows { tree::behind_link(path.bytes()) } else { None };
        let path = behind.as_ref().map_or(path.bytes(), |behind| behind.as_bytes());
        let owned = |id, status| {
            process::owner(id).map_or(status, |who| Status {
                user: who.user.effective,
                group: who.group.effective,
                ..status
            })
        };
        let rights = if path.strip_prefix(b"/proc/").is_some_and(takes_data) { 0o644 } else { 0o444 };
        Ok(match find(path).ok_or(Error::Failed)? {
            Node::Directory if let Some(name) = without_last_slash(path).strip_prefix(b"/proc/") => {
                let whose = process::of_directory(name).map(|id| (id, 0o555));
                let descriptors = || process::with_descriptors(name).map(|process| (process.id(), 0o500));
                match whose.or_else(descriptors) {
                    Some((id, mode)) => owned(id, Status::new(Kind::Directory, mode)),
                    None => Status::new(Kind::Directory, 0o555),
                }
            }
            Node::Directory => Status::new(Kind::Directory, 0o755),
            Node::Link(target) => Status { size: target.len() as u64, ..Status::new(Kind::Link, 0o777) },
            Node::Disk { region } => {
                const DISK: u32 = 6;
                let device = device_number(region.number.into());
                Status { device, group: DISK, size: region.bytes(), ..Status::new(Kind::Disk, 0o660) }
            }
            Node::Device { number } => {
                let (mode, group) = hardware::rights(path.strip_prefix(b"/dev/").unwrap_or_default());
                Status { device: number, group, ..Status::new(Kind::Device, mode) }
            }
            Node::Tree { is_setting: true, .. } => Status::new(Kind::File, 0o644),
            Node::Process(id, b"mem") => owned(id, Status::new(Kind::File, 0o600)),
            Node::Process(id, file) if process::is_private(file) => owned(id, Status::new(Kind::File, 0o400)),
            Node::Process(id, _) => owned(id, Status::new(Kind::File, rights)),
            Node::Kernel(_) | Node::Hardware(_) | Node::Tree { .. } => Status::new(Kind::File, rights),
        })
    }

    fn read_link(&self, path: &Path, out: &mut [u8]) -> Result<usize> {
        let Some(Node::Link(target)) = find(path.bytes()) else { return Err(Error::Failed) };
        Ok(super::memory::part_of(&target, 0, out))
    }

    fn list(&self, path: &Path, show: &mut dyn FnMut(&Entry) -> bool) -> Result<()> {
        if let Some(process) = process_with_threads(without_last_slash(path.bytes())) {
            let mut ids = [0; 256];
            let count = process.with_tasks(|tasks| ids.iter_mut().zip(tasks).map(|(id, task)| *id = task.id).count());
            ids[..count].iter().all(|id| show(&Entry::new(id.to_string().as_bytes(), 0)));
            return Ok(());
        }
        let below_proc = without_last_slash(path.bytes()).strip_prefix(b"/proc/").unwrap_or_default();
        if let Some(process) = process::with_descriptors(below_proc) {
            descriptors::numbers(process).all(|number| show(&Entry::new(number.to_string().as_bytes(), 0)));
            return Ok(());
        }
        if without_last_slash(path.bytes()) == b"/proc" && !list_processes(show) {
            return Ok(());
        }
        if is_process(without_last_slash(path.bytes())) {
            let threads = Entry { is_directory: true, ..Entry::new(b"task", 0) };
            _ = process::FILES.iter().all(|name| show(&Entry { kind: FILE, ..Entry::new(name, 0) })) && show(&threads);
            return Ok(());
        }
        if let Some(items) = tree::list(path.bytes()) {
            items.iter().all(|item| {
                let is_directory = item.kind == tree::Kind::Directory;
                let kind = if matches!(item.kind, tree::Kind::Link(_)) { LINK } else { FILE };
                show(&Entry { is_directory, kind, ..Entry::new(item.name.as_bytes(), 0) })
            });
            return Ok(());
        }
        if without_last_slash(path.bytes()) == b"/dev" {
            for disk in storage::names::all() {
                let names = [&disk.name].into_iter().chain(disk.parts.iter().map(|part| &part.name));
                if !names.into_iter().all(|name| show(&Entry { kind: BLOCKS, ..Entry::new(name.as_bytes(), 0) })) {
                    return Ok(());
                }
            }
            let free = loops::NAMES.iter().enumerate().filter(|&(number, _)| loops::setup(number).is_none());
            if !free.into_iter().all(|(_, name)| show(&Entry { kind: BLOCKS, ..Entry::new(name.to_bytes(), 0) })) {
                return Ok(());
            }
        }
        if without_last_slash(path.bytes()) == b"/dev/bus/usb/001" {
            let numbers = xhci::numbers();
            _ = numbers
                .iter()
                .all(|number| show(&Entry { kind: DEVICE, ..Entry::new(format!("{number:03}").as_bytes(), 0) }));
            return Ok(());
        }
        let mut names = [None; FILES.len()];
        let mut add = |names_there: &mut dyn Iterator<Item = &'static [u8]>| {
            names.iter_mut().zip(names_there).for_each(|(place, name)| *place = Some(name));
        };
        match without_last_slash(path.bytes()) {
            b"/proc" => add(&mut FILES.iter().map(|(name, _)| *name).filter(|name| !name.contains(&b'/'))),
            b"/dev" => {
                let graphics = hardware::has_graphics().then_some(&b"dri"[..]);
                let sound = [&b"dsp"[..], b"snd"].into_iter().filter(|_| audio::is_there());
                let camera = camera::is_there().then_some(&b"video0"[..]);
                let guests = guests::are_possible().then_some(&b"kvm"[..]);
                add(&mut graphics
                    .into_iter()
                    .chain(sound)
                    .chain(camera)
                    .chain(guests)
                    .chain([&b"bus"[..]])
                    .chain(DEVICES));
            }
            b"/dev/snd" => add(&mut hardware::alsa_devices()),
            b"/dev/bus" => add(&mut [&b"usb"[..]].into_iter()),
            b"/dev/bus/usb" => add(&mut [&b"001"[..]].into_iter()),
            b"/dev/dri" => add(&mut hardware::has_graphics().then_some(hardware::GRAPHICS_NODE).into_iter()),
            _ => {}
        }
        let kind = if path.bytes().starts_with(b"/dev") { DEVICE } else { FILE };
        names.iter().map_while(|name| *name).all(|name| {
            let is_directory = matches!(name, b"dri" | b"snd" | b"bus" | b"usb" | b"001");
            show(&Entry { kind, is_directory, ..Entry::new(name, 0) })
        });
        Ok(())
    }

    fn write(&self, path: &Path, data: &[u8]) -> Result<usize> {
        let path = path.bytes();
        let done = match path.strip_prefix(b"/dev/") {
            Some(b"full") if !data.is_empty() => return Err(Error::Full),
            Some(name) if blocks::is_name(name) => return write_disk(name, 0, data),
            Some(name) => write_device(name, data),
            None if path.starts_with(b"/sys/") => tree::write(path, data),
            None => path.strip_prefix(b"/proc/").and_then(|name| write_kernel(name, data)),
        };
        done.map(|()| data.len()).ok_or(Error::Failed)
    }

    fn write_at(&self, path: &Path, offset: u64, data: &[u8]) -> Result<usize> {
        if let Some(len) = write_memory_of(path.bytes(), offset, data) {
            return Ok(len);
        }
        if let Some(name) = path.bytes().strip_prefix(b"/dev/").filter(|name| blocks::is_name(name)) {
            return write_disk(name, offset, data);
        }
        self.write(path, data)
    }

    fn is_ready(&self, path: &Path) -> bool {
        let has_signal = |process| signals::first_for_descriptor(process).is_some();
        path.bytes() != b"/proc/self/sigfd" || processes::Process::current().is_some_and(has_signal)
    }
}
