use alloc::vec::Vec;
use core::fmt::{self, Write};

use net::tcp::Read;

use super::stream::Stream;
use super::{ShownMac, lease, mac, server, settings, zeroed};
use crate::memory::frames;
use crate::once::Once;
use crate::start::{next, trial};
use crate::storage::cache;
use crate::task::{account, sleep_ms};
use crate::{acpi, cards, console, cpu, files, log, pci, timer};

const PORT: u16 = 2323;
const WAIT_MS: u64 = 3_600_000;
const IDLE_MS: u64 = 300_000;
const LONGEST_LINE: usize = 1023;
const LARGEST_SHOWN: usize = 64 * 1024 - 1;
const PROMPT: &str = "netcon> ";
const WRONG_KEY_MS: u64 = 1000;

/// Whoever reaches the console can read every file and start another kernel.
static KEY: Once<Vec<u8>> = Once::new();

pub fn lock_with(key: &[u8]) {
    KEY.get(|| key.to_vec());
}

const HELP: &str = "commands:\r
  help            this list\r
  dmesg           kernel log ring (klog)\r
  mem             physical memory usage\r
  ps              task table\r
  cpu             online CPU cores\r
  uptime          seconds since boot\r
  net             /proc/net (iface + ARP/DNS)\r
  ip              our IP/gw/dns/mac\r
  pci             enumerate the PCI bus\r
  bcache          unified block-cache stats\r
  ls [path]       list a directory (default /)\r
  cat <path>      dump a file\r
  echo <text>     echo text back (link test)\r
  boot <path> [options]  start that kernel instead of this one\r
  keep            end the trial of this kernel\r
  reboot          reset the machine (ACPI)\r
  quit            close this session\r
";

struct Output {
    stream: Stream,
    bytes: [u8; 1024],
    len: usize,
}

impl Output {
    fn send(&mut self) -> fmt::Result {
        let len = core::mem::take(&mut self.len);
        self.stream.write(&self.bytes[..len]).ok_or(fmt::Error)
    }

    fn add(&mut self, bytes: &[u8]) -> fmt::Result {
        for &byte in bytes {
            self.bytes[self.len] = byte;
            self.len += 1;
            if self.len == self.bytes.len() {
                self.send()?;
            }
        }
        Ok(())
    }
}

impl Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.add(text.as_bytes())
    }
}

fn print_memory(out: &mut Output) -> fmt::Result {
    let (total, free) = (frames::bytes_of_ram(), frames::bytes_free());
    let used = total - free;
    let percent = (used * 100).checked_div(total).unwrap_or(0);
    let [total, free, used] = [total, free, used].map(|bytes| bytes >> 20);
    write!(out, "phys mem: {total} MiB total, {free} MiB free, {used} MiB used ({percent}%)\r\n")
}

fn print_tasks(out: &mut Output) -> fmt::Result {
    const STATES: [&str; 5] = ["READY", "RUN", "BLOCK", "DEAD", "STOP"];
    let tasks = account::snapshot().unwrap_or_default();
    write!(out, " id  state  ring   run_ms   switches\r\n")?;
    for task in &tasks {
        let state = usize::try_from(task.state).ok().and_then(|state| STATES.get(state)).unwrap_or(&"?");
        let ring = if task.proc_.is_null() { "kernel" } else { "ring3 " };
        write!(out, " {}   {state}  {ring}  {}   {}\r\n", task.id, task.run_ms, task.nswitch)?;
    }
    write!(out, "tasks: {}\r\n", tasks.len())
}

fn print_addresses(out: &mut Output) -> fmt::Result {
    let (own, gateway, name_server) = settings(|settings| (settings.own, settings.gateway, settings.name_server));
    write!(out, "ip  {own}\r\ngw  {gateway}\r\ndns {name_server}\r\nmac {}\r\n", ShownMac(mac()))
}

fn print_directory(out: &mut Output, path: &[u8]) -> fmt::Result {
    let mut count = 0;
    let mut result = Ok(());
    let list = files::list(if path.is_empty() { b"/" } else { path }, &mut |entry| {
        count += 1;
        result = out.add(entry.name);
        if entry.size != 0 {
            result = result.and_then(|()| write!(out, "  ({})", entry.size));
        }
        result = result.and_then(|()| out.write_str("\r\n"));
        result.is_ok()
    });
    match list {
        Ok(()) => result.and_then(|()| write!(out, "entries: {count}\r\n")),
        Err(_) => out.write_str("ls: cannot list (unsupported or not found)\r\n"),
    }
}

fn print_file(out: &mut Output, path: &[u8]) -> fmt::Result {
    if path.is_empty() {
        return out.write_str("cat: usage: cat <path>\r\n");
    }
    let mut room = zeroed(LARGEST_SHOWN).ok_or(fmt::Error)?;
    let has_end = !path.starts_with(b"/dev/");
    let mut offset = 0;
    loop {
        let Ok(len) = files::read_at(path, offset, &mut room) else { return out.write_str("cat: cannot read\r\n") };
        out.add(&room[..len])?;
        offset += len as u64;
        if len < room.len() || !has_end {
            return if room[..len].ends_with(b"\n") { Ok(()) } else { out.write_str("\r\n") };
        }
    }
}

fn run(out: &mut Output, line: &[u8]) -> fmt::Result {
    let line = line.trim_ascii_start();
    let end = line.iter().position(|&byte| byte == b' ').unwrap_or(line.len());
    let (command, rest) = (&line[..end], line[end..].trim_ascii_start());
    match command {
        b"" => Ok(()),
        b"help" => out.write_str(HELP),
        b"dmesg" => console::recent(LARGEST_SHOWN).try_for_each(|byte| out.add(&[byte])),
        b"mem" => print_memory(out),
        b"ps" => print_tasks(out),
        b"cpu" => write!(out, "cpus online: {} (this core apic id {})\r\n", cpu::count(), cpu::this()),
        b"uptime" => write!(out, "uptime: {}.{} s\r\n", timer::ms() / 1000, timer::ms() / 100 % 10),
        b"net" => super::print(out),
        b"ip" => print_addresses(out),
        b"pci" => pci::print(out),
        b"bcache" => cache::print(out),
        b"ls" => print_directory(out, rest),
        b"cat" => print_file(out, rest),
        b"echo" => out.add(rest).and_then(|()| out.write_str("\r\n")),
        b"boot" => {
            let (path, options) = rest.split_at(rest.iter().position(|&byte| byte == b' ').unwrap_or(rest.len()));
            out.write_str("starting it...\r\n")?;
            out.send()?;
            let prepared = next::prepare(path, &next::command_line(options.trim_ascii()));
            let refused = prepared.map_or_else(|refused| refused, |prepared| next::start(&prepared));
            write!(out, "boot: refused ({refused:?})\r\n")
        }
        b"keep" => out.write_str(if trial::keep() { "kept\r\n" } else { "there is no trial\r\n" }),
        b"reboot" => {
            out.write_str("rebooting...\r\n")?;
            out.send()?;
            out.stream.close();
            acpi::restart()
        }
        b"quit" | b"exit" => {
            out.write_str("bye\r\n")?;
            out.send()?;
            Err(fmt::Error)
        }
        _ => {
            out.write_str("unknown command: ")?;
            out.add(line)?;
            out.write_str(" (try 'help')\r\n")
        }
    }
}

fn serve(out: &mut Output) -> fmt::Result {
    let key = KEY.done();
    let mut is_open = key.is_none();
    let greeting = if is_open { "type 'help'" } else { "the first line is the key" };
    write!(out, "\r\nOS-DEV network debug console (netcon) — {greeting}\r\n{PROMPT}")?;
    let (mut line, mut len, mut received) = ([0; LONGEST_LINE], 0, [0; 2048]);
    let mut last = 0;
    loop {
        out.send()?;
        let Read::Data(count) = out.stream.read(&mut received, IDLE_MS) else { return Ok(()) };
        for &byte in &received[..count] {
            let is_second_half = byte == b'\n' && last == b'\r';
            last = byte;
            if is_second_half {
                continue;
            }
            if matches!(byte, b'\n' | b'\r') {
                let line = &line[..core::mem::take(&mut len)];
                if is_open {
                    run(out, line)?;
                } else if key.is_some_and(|key| key == line) {
                    is_open = true;
                } else {
                    sleep_ms(WRONG_KEY_MS);
                    return out.write_str("wrong key\r\n").and_then(|()| out.send());
                }
                out.write_str(PROMPT)?;
            } else if len < line.len() {
                line[len] = byte;
                len += 1;
            }
        }
    }
}

pub fn serve_console() {
    if !cards::is_there() {
        return log!("[netcon] no supported NIC found — debug console unavailable");
    }
    let source = if lease::get().is_some() { "DHCP lease" } else { "static/no-lease" };
    let own = settings(|settings| settings.own);
    log!("[netcon] debug console on tcp {own}:{PORT}  ({source}, mac {})", ShownMac(mac()));
    loop {
        if let Some(stream) = server::accept(PORT, WAIT_MS) {
            let _ = serve(&mut Output { stream, bytes: [0; 1024], len: 0 });
            stream.close();
        }
    }
}
