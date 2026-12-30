use alloc::format;
use alloc::vec::Vec;

use ::net::Address;

use super::browser;
use super::options::Options;
use super::steps::{Step, probe, run};
use crate::memory::{flush, frames};
use crate::processes::{end, start};
use crate::{files, log, net, task};

const PROBES: [&str; 77] = [
    "lxzero",
    "lxnone",
    "lxsigctx",
    "lxcowprot",
    "lxstack",
    "lxtsig",
    "lxtls",
    "lxlock",
    "lxranges",
    "lxnread",
    "lxmadv",
    "lxmsg",
    "lxtlsmany",
    "lxsockopt",
    "lxcow",
    "lxrelo",
    "lxwrite",
    "lxpriv",
    "lxcalls",
    "lxedges",
    "lxcwd",
    "lxcage",
    "lxanon",
    "lxisa",
    "lxnbpipe",
    "lxpollout",
    "lxpty",
    "lxjobs",
    "lxshcow",
    "lxshfile",
    "lxwait",
    "lxcontrols",
    "lxtrace",
    "lxepoll",
    "lxevents",
    "lxlongname",
    "lxsig",
    "lxfutex",
    "lxtime",
    "lxfileio",
    "lxtimes",
    "lxattributes",
    "lxvolatile",
    "lxbox",
    "lxmmap",
    "lxfmap",
    "lxvmagap",
    "lxscm",
    "lxlocal",
    "lxrecv",
    "lxanswers",
    "lxmany",
    "lxwatch",
    "lxcold",
    "lxmemfd",
    "lxtcp",
    "lxbind",
    "lxip6",
    "lxmarks",
    "lxif",
    "lxnetlink",
    "lxselect",
    "lxthread",
    "lxstart",
    "lxexec",
    "lxasync",
    "lxusers",
    "lxqueued",
    "lxsplice",
    "lxkeyed",
    "lxusage",
    "lxshare",
    "lxpages",
    "lxlarge",
    "lxmount",
    "lxlinks",
    "lxfilter",
];

/// The same program with and without shared libraries, at any address and at a fixed one.
const SHAPES: [&str; 4] = ["/disk2/lxstatic", "/disk2/lxdyn", "/disk2/lxnopie", "/disk2/lxnopiedyn"];

const DIRECTORIES: [&str; 30] = [
    "/disk2/root",
    "/disk2/root/.config",
    "/disk2/root/.cache",
    "/disk2/root/.local",
    "/disk2/root/.local/share",
    "/disk2/etc",
    "/disk2/tmp",
    "/disk2/tmp/firefox",
    "/disk2/root/.mozilla",
    "/disk2/root/.mozilla/firefox",
    "/disk2/root/.cache/mozilla",
    "/disk2/root/.cache/mozilla/firefox",
    "/disk2/root/.claude",
    "/disk2/root/.claude/telemetry",
    "/disk2/root/.claude/plugins",
    "/disk2/root/.claude/projects",
    "/disk2/root/.claude/statsig",
    "/disk2/root/.claude/todos",
    "/disk2/root/.claude/backups",
    "/disk2/root/.claude/skills",
    "/disk2/root/.claude/plugins/cache",
    "/disk2/root/.claude/plans",
    "/disk2/root/.claude/sessions",
    "/disk2/root/.claude/shell-snapshots",
    "/disk2/root/.cache/fontconfig",
    "/disk2/var",
    "/disk2/var/cache",
    "/disk2/var/cache/fontconfig",
    "/disk2/var/lib",
    "/disk2/var/lib/dbus",
];

const MACHINE_ID: &str = "05de05de05de05de05de05de05de05de\n";
const FILES: [(&str, &str); 4] = [
    ("/disk2/etc/hosts", "127.0.0.1\tlocalhost\n::1\tlocalhost\n"),
    ("/disk2/etc/host.conf", "multi on\n"),
    ("/disk2/etc/machine-id", MACHINE_ID),
    ("/disk2/var/lib/dbus/machine-id", MACHINE_ID),
];

fn clean_up() {
    const UNTIL_THEY_HAVE_ENDED_MS: u64 = 200;
    task::sleep_ms(UNTIL_THEY_HAVE_ENDED_MS);
    end::clean_up();
    files::shared_pages::make_room(|| false);
}

fn count_lost_memory() {
    const TIMES: usize = 10;
    let run = || run("/disk2/lxprobes", &["lxblocked"], 60);
    let first = run();
    clean_up();
    let before = frames::bytes_free();
    let code = (0..TIMES).fold(first, |code, _| code | run());
    clean_up();
    let lost = before.saturating_sub(frames::bytes_free()) >> 10;
    log!("[lxabi] lxblocked exit -> {code}, {lost} KiB lost");
}

fn show_root() {
    match files::status(b"/disk2", true) {
        Ok((status, _)) => log!(
            "[lxabi] root /disk2: mode {:#o} size {} (dir={})",
            status.mode,
            status.size,
            u8::from(status.is_directory())
        ),
        Err(_) => log!("[lxabi] root /disk2: vfs_stat FAILED -- a Linux process cannot stat its own cwd"),
    }
}

pub fn name_the_servers() {
    let (.., server) = net::addresses();
    if server == Address::NONE {
        return log!("[lxabi] no DHCP lease with a DNS server yet; getaddrinfo will report EAI_AGAIN");
    }
    let text = format!("nameserver {server}\nnameserver 8.8.8.8\noptions timeout:2 attempts:5 single-request\n");
    if files::write(b"/disk2/etc/resolv.conf", text.as_bytes()).is_err() {
        return log!("[lxabi] could not write /etc/resolv.conf -- getaddrinfo will report EAI_AGAIN");
    }
    log!(
        "[lxabi] /etc/resolv.conf -> {} bytes, nameserver {server} (from the DHCP lease) + fallback 8.8.8.8, timeout:2 \
         attempts:5",
        text.len()
    );
}

fn prepare_files() {
    for name in DIRECTORIES {
        if !matches!(files::make_directory(name.as_bytes()), Ok(()) | Err(files::Error::Exists)) {
            log!("[lxabi] could not make {name}");
        }
    }
    for (name, content) in FILES {
        if files::write(name.as_bytes(), content.as_bytes()).is_err() {
            log!("[lxabi] could not write {name}");
        }
    }
    name_the_servers();
}

fn run_probes() {
    const LONGEST_S: u64 = 60;
    for name in PROBES {
        probe(name, &[]);
    }
    count_lost_memory();
    for path in SHAPES {
        run(path, &[], LONGEST_S);
    }
    probe("lxfault", &[]);
    log!("[lxabi] TLB shootdowns performed: {}", flush::count());
}

pub fn run_programs(options: &Options) {
    options.variables().for_each(start::set_for_all);
    show_root();
    prepare_files();
    if options.lxdesktop {
        browser::start_display();
        options.programs().for_each(start_program);
        return log!("[lxabi] Linux environment ready; skipping the test suite (lxdesktop)");
    }
    if options.lxabitest && start::linux(b"/disk2/hellofree", &[]).is_none() {
        log!("[FAIL] lxabi: could not load /disk2/hellofree");
    }
    if options.probes {
        run_probes();
    }
    if options.lxstress {
        probe("lxstress", &[]);
    }
    if options.lxmapcmp {
        probe("lxmapcmp", &[]);
    }
    if options.starts_wayland() {
        browser::run_clients(options);
    }
    if options.ffshot {
        browser::save_picture_of_page();
    }
    super::tools::run_programs(options);
    if options.lxinettest {
        probe("lxinet", &[]);
        probe("lxgai", &[]);
    }
    if options.lxport {
        probe("lxport", &[]);
    }
    if options.lxdns && !options.starts_browser() {
        probe("lxdns", &["1", "200", "50"]);
        probe("lxdns", &["12", "80", "30"]);
    }
    options.programs().for_each(start_program);
}

fn start_program(command: &[u8]) {
    let mut words = command.split(|&byte| byte == b',');
    let path = [b"/disk2", words.next().unwrap_or(b"")].concat();
    let arguments: Vec<&[u8]> = words.collect();
    match start::linux(&path, &arguments) {
        Some(process) => log!("[run] {} is pid {}", command.escape_ascii(), process.id()),
        None => log!("[run] {} could not be started", command.escape_ascii()),
    }
}

pub fn run_graphics_programs(options: &Options) {
    if options.lxgl {
        let platform = if options.wltest {
            start::set_for_next(b"LXGL_WAYLAND=1");
            "the GL chain: EGL -> Mesa virgl -> our render node -> the host GPU (WAYLAND platform, as Firefox does it)"
        } else {
            "the GL chain: EGL -> Mesa virgl -> our render node -> the host GPU (surfaceless)"
        };
        Step::new(platform, "/disk2/lxgl", &[], 60, "lxgl exit").run("lxabi");
    }
    if options.lxnvdrm {
        probe("lxnvdrm", &[]);
    }
    if options.lxdrm {
        probe("lxdrm", &[]);
        if options.wltest {
            probe("lxwlcard", &[]);
        }
    }
}
