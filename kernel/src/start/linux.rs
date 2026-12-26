use alloc::format;

use super::browser;
use super::options::Options;
use super::steps::{Probe, Step, run, run_all};
use crate::memory::{flush, frames};
use crate::processes::{end, start};
use crate::{files, log, net, task};

const FIRST_PROBES: [Probe; 8] = [
    Probe::new("the zero-fill/COW probe", "/disk2/lxzero", 180),
    Probe::new("the PROT_NONE probe", "/disk2/lxnone", 120),
    Probe::new("the signal-context probe", "/disk2/lxsigctx", 120),
    Probe::new("the mprotect-over-COW probe", "/disk2/lxcowprot", 120),
    Probe::new("the stack-bounds probe", "/disk2/lxstack", 120),
    Probe::new("the per-thread signal probe", "/disk2/lxtsig", 180),
    Probe::new("the per-thread TLS probe", "/disk2/lxtls", 180),
    Probe::new("the record-lock probe", "/disk2/lxlock", 120),
];

const MORE_PROBES: [Probe; 7] = [
    Probe::new("the readable-byte-count probe", "/disk2/lxnread", 120),
    Probe::new("the madvise purge probe", "/disk2/lxmadv", 120),
    Probe::new("the sendmsg/recvmsg errno probe", "/disk2/lxmsg", 120),
    Probe::new("the 120-thread TLS probe", "/disk2/lxtlsmany", 600),
    Probe::new("the socket-option probe", "/disk2/lxsockopt", 120),
    Probe::new("the concurrent-COW probe", "/disk2/lxcow", 300),
    Probe::new("the ld.so relocation probe", "/disk2/lxrelo", 120),
];

const PROBES_WITH_FILES: [Probe; 9] = [
    Probe::new("the argument probe", "/disk2/lxcalls", 60),
    Probe::new("the root-directory probe", "/disk2/lxcwd", 60),
    Probe::new("the reserve/align/trim (pointer cage) probe", "/disk2/lxcage", 120),
    Probe::new("the anonymous-shared-file probe", "/disk2/lxanon", 60),
    Probe::new("the vector-ISA probe", "/disk2/lxisa", 60),
    Probe::new("the non-blocking-pipe probe", "/disk2/lxnbpipe", 60),
    Probe::new("the POLLOUT-honesty probe", "/disk2/lxpollout", 60),
    Probe::new("the pty probe", "/disk2/lxpty", 60),
    Probe::new("the shared-mapping-across-fork probe", "/disk2/lxshcow", 60),
];

const CAGE_PROBES: [Probe; 2] = [
    Probe::new("the EXACT-ARGUMENTS cage probe", "/disk2/lxcage3", 120),
    Probe::new("the pointer-cage probe", "/disk2/lxgcage", 120),
];

const PROBES_OF_PROCESSES: [Probe; 6] = [
    Probe::new("the subprocess-lifecycle probe", "/disk2/lxwait", 120),
    Probe::new("the edge-triggered epoll probe", "/disk2/lxepoll", 90),
    Probe::new("the long-filename round-trip probe", "/disk2/lxlongname", 90),
    Probe::new("the signal-disposition probe", "/disk2/lxsig", 90),
    Probe::new("the futex-across-a-COW-break probe", "/disk2/lxfutex", 120),
    Probe::new("the absolute-deadline probe", "/disk2/lxtime", 90),
];

const FULL_TESTS: [Probe; 9] = [
    Probe::beside_the_others("the MAP_FIXED mmap test", "/disk2/lxmmap"),
    Probe::beside_the_others("the file-backed mmap (offset) test", "/disk2/lxfmap"),
    Probe::beside_the_others("the big-mmap VMA overlap test", "/disk2/lxvmagap"),
    Probe::new("a NON-PIE (ET_EXEC) binary", "/disk2/lxnopie", 120),
    Probe::new("the memfd + SCM_RIGHTS test", "/disk2/lxscm", 120),
    Probe::new("the memfd OWNERSHIP test", "/disk2/lxmemfd", 120),
    Probe::new("a NON-PIE DYNAMIC binary", "/disk2/lxnopiedyn", 120),
    Probe::beside_the_others("a DYNAMICALLY-LINKED binary", "/disk2/lxdyn"),
    Probe::new("a REAL PTHREADS binary", "/disk2/lxthread", 120),
];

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
}

fn count_lost_memory() {
    const TIMES: usize = 10;
    let run = || run("/disk2/lxblocked", &[], 60);
    let first = run();
    clean_up();
    let before = frames::bytes_free();
    let code = (0..TIMES).fold(first, |code, _| code | run());
    clean_up();
    let lost = before.saturating_sub(frames::bytes_free()) >> 10;
    log!("[lxabi] LXBLOCKED exit -> {code}, {lost} KiB lost");
}

fn run_first_probes(options: &Options) {
    FIRST_PROBES.iter().for_each(Probe::run);
    count_lost_memory();
    MORE_PROBES.iter().for_each(Probe::run);
    Probe::new("the edit-tool write-path probe", "/disk2/lxwrite", 120).run_with(&["/src"]);
    Probe::new("the private-file-mapping probe", "/disk2/lxpriv", 180).run();
    if options.lxmapcmp {
        Probe::new("a comparison of whole mapped libraries with their files", "/disk2/lxmapcmp", 900).run();
    }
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

fn name_the_servers() {
    let (.., server) = net::addresses();
    if server.0 == [0; 4] {
        return log!("[lxabi] no DNS server in the lease; getaddrinfo will report EAI_AGAIN");
    }
    let text = format!("nameserver {server}\nnameserver 8.8.8.8\noptions timeout:2 attempts:5 single-request\n");
    if files::write(b"/disk2/etc/resolv.conf", text.as_bytes()).is_err() {
        return log!("[lxabi] could not write /etc/resolv.conf -- getaddrinfo will report EAI_AGAIN");
    }
    let source = if net::has_lease() {
        "from the DHCP lease"
    } else {
        "the compiled-in SLIRP default -- NO DHCP LEASE, so this only resolves under QEMU user-mode networking"
    };
    log!(
        "[lxabi] /etc/resolv.conf -> {} bytes, nameserver {server} ({source}) + fallback 8.8.8.8, timeout:2 attempts:5",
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

fn run_probes_with_files(options: &Options) {
    log!("[lxabi] launching a host-built static-PIE Linux binary from /disk2...");
    if start::linux(b"/disk2/hellofree", &[]).is_none() {
        log!("[FAIL] lxabi: could not load /disk2/hellofree");
    }
    PROBES_WITH_FILES.iter().for_each(Probe::run);
    if options.lxcagetest {
        CAGE_PROBES.iter().for_each(Probe::run);
    }
    PROBES_OF_PROCESSES.iter().for_each(Probe::run);
    if options.lxfaulttest || options.lxfulltest {
        let path = if options.lxfulltest { "/disk2/hellolibc" } else { "/disk2/lxfault" };
        Probe::beside_the_others("a binary expected to FAULT (M1941 regression)", path).run();
    }
    if options.lxfulltest {
        Probe::beside_the_others("a glibc file-I/O binary", "/disk2/lxfileio").run();
        Probe::beside_the_others("the fork/execve/pipe demo", "/disk2/lxbox").run_with(&["pipe"]);
        FULL_TESTS.iter().for_each(Probe::run);
        log!("[lxabi] TLB shootdowns performed: {}", flush::count());
    }
}

const SOCKETS: [Step; 2] = [
    Step::new("launching the AF_INET socket test (DNS + HTTP over poll)", "/disk2/lxinet", &[], 60, "lxinet exit"),
    Step::new("launching the glibc getaddrinfo probe", "/disk2/lxgai", &[], 60, "lxgai exit"),
];

const SIGNAL_CONTEXT: Step =
    Step::new("the signal context a JVM depends on, asked directly", "/disk2/lxsigctx", &[], 120, "lxsigctx exit");

const PORTS: Step =
    Step::new("480 datagram sockets at once: does any local port repeat?", "/disk2/lxport", &[], 120, "lxport exit");

const NAMES: [Step; 2] = [
    Step::new(
        "getaddrinfo, ARM 1 of 2: 1 thread x 200 lookups (the control)",
        "/disk2/lxdns",
        &["1", "200", "50"],
        300,
        "lxdns serial exit",
    ),
    Step::new(
        "getaddrinfo, ARM 2 of 2: 12 threads x 80 lookups (the treatment)",
        "/disk2/lxdns",
        &["12", "80", "30"],
        300,
        "lxdns concurrent exit",
    ),
];

fn set_environment(options: &Options) {
    let variables: [(bool, &[&str]); 4] = [
        (options.lxnojit, &["BUN_JSC_useJIT=0"]),
        (options.lxnogc, &["BUN_JSC_useConcurrentGC=0"]),
        (options.lxnogen, &["BUN_JSC_useGenerationalGC=0"]),
        (options.glverbose, &["EGL_LOG_LEVEL=debug", "MESA_DEBUG=1", "LIBGL_DEBUG=verbose"]),
    ];
    let wanted = variables.into_iter().filter(|(is_set, _)| *is_set).flat_map(|(_, variables)| variables);
    wanted.for_each(|variable| start::set_for_all(variable.as_bytes()));
}

pub fn run_programs(options: &Options) {
    set_environment(options);
    if options.starts_probes() {
        run_first_probes(options);
    }
    if options.lxstress {
        Probe::new("STRESS: mmap/thread/futex/signal churn", "/disk2/lxstress", 900).run();
    }
    show_root();
    prepare_files();
    if options.lxdesktop {
        browser::start_display();
        return log!("[lxabi] Linux environment ready; skipping the test suite (lxdesktop)");
    }
    run_probes_with_files(options);
    if options.starts_wayland() {
        browser::run_clients(options);
    }
    if options.ffshot {
        browser::save_picture_of_page();
    }
    super::tools::run_programs(options);
    if options.lxinettest {
        run_all("lxabi", &SOCKETS);
    }
    if options.lxsigctx {
        SIGNAL_CONTEXT.run("lxabi");
    }
    if options.lxport {
        PORTS.run("lxabi");
    }
    if options.lxdns && !options.starts_browser() {
        run_all("lxabi", &NAMES);
    }
}

pub fn run_graphics_programs(options: &Options) {
    let step = |does, path, most_s, result| Step::new(does, path, &[], most_s, result);
    if options.lxgl {
        let platform = if options.ffgpu {
            start::set_for_next(b"LXGL_WAYLAND=1");
            "the GL chain: EGL -> Mesa virgl -> our render node -> the host GPU (WAYLAND platform, as Firefox does it)"
        } else {
            "the GL chain: EGL -> Mesa virgl -> our render node -> the host GPU (surfaceless)"
        };
        step(platform, "/disk2/lxgl", 60, "lxgl exit").run("lxabi");
    }
    if options.lxnvdrm {
        let does = "the nouveau render node: VERSION, NVIF, GETPARAM, drmGetDevice2, then Mesa's nvc0 via gbm";
        step(does, "/disk2/lxnvdrm", 60, "lxnvdrm exit").run("lxabi");
    }
    if options.lxdrm {
        step("the DRM render node: VERSION, GETPARAM, GET_CAPS", "/disk2/lxdrm", 30, "lxdrm exit").run("lxabi");
    }
}
