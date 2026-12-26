use alloc::vec::Vec;
use core::sync::atomic::Ordering::Relaxed;

use super::options::Options;
use super::steps::{probe, run};
use crate::cpu::fault;
use crate::linux_calls::record::{self, Of};
use crate::processes::{Process, report, start};
use crate::storage::ata::STATISTICS;
use crate::task::{self, new::Plan};
use crate::{files, futex, log, timer, wayland};

const FIREFOX: &str = "/disk2/usr/lib64/firefox/firefox";
const NEW_BROWSER: [&[u8]; 2] = [b"--no-remote", b"--new-instance"];
const PAGE_COLOUR: u32 = 0x10_1820;
const SMALLEST_BROWSER: [i32; 2] = [640, 480];

fn start_client(options: &Options) {
    const STEP_MS: u64 = 10;
    const STEPS: usize = 6000;
    const FIRST_STEPS: usize = 60;
    if options.wlraw {
        log!("[wl] raw handshake client...");
        probe("lxwlraw", &[]);
    }
    log!("[wl] spawning a real libwayland client...");
    start::linux(b"/disk2/lxwl", &[]);
    for step in 0..STEPS {
        task::sleep_ms(STEP_MS);
        if wayland::counts().commits > 0 && step > FIRST_STEPS {
            break;
        }
    }
}

fn addresses_in_file() -> Vec<Vec<u8>> {
    const MOST_TABS: usize = 8;
    let mut text = [0; 2047];
    let len = files::read_at(b"/disk2/ffurl.txt", 0, &mut text).unwrap_or(0);
    let lines = text[..len].split(|byte| byte.is_ascii_control()).filter(|line| !line.is_empty());
    lines.take(MOST_TABS).map(<[u8]>::to_vec).collect()
}

fn pages(options: &Options) -> Vec<Vec<u8>> {
    if options.ffurl {
        let addresses = addresses_in_file();
        if let Some(first) = addresses.first() {
            let kind = if first.starts_with(b"https") { "https" } else { "not https" };
            let (count, len) = (addresses.len(), first.len());
            log!("[ff] {count} URL(s) from /disk2/ffurl.txt -> {count} tab(s); first is {len} chars, {kind}");
            return addresses;
        }
        log!(
            "[ff] -append ffurl given but /disk2/ffurl.txt is missing or empty -- put the address in ./ffurl.txt and \
             rebuild build/ext2.img"
        );
    }
    Vec::from([b"file:///ffpage.html".to_vec()])
}

fn start_browser(options: &Options) -> Option<Process> {
    if options.lxgtk3 {
        log!("[ff] spawning the GTK3 control instead of Firefox");
        return start::linux(b"/disk2/lxgtk3", &[]);
    }
    let pages = pages(options);
    let arguments: Vec<&[u8]> = NEW_BROWSER.into_iter().chain(pages.iter().map(Vec::as_slice)).collect();
    log!("[ff] spawning FIREFOX against our compositor...");
    start::linux(FIREFOX.as_bytes(), &arguments)
}

fn show_browser(options: &Options) {
    const STACK_SIZE: u64 = 64 * 1024;
    probe("lxmapcmp", &["--small", "65536"]);
    let id = start_browser(options).map_or(-1, Process::id);
    log!("[ff] firefox pid {id}");
    if options.lxdns {
        let id = start::linux(b"/disk2/lxprobes", &[b"lxdns", b"6", b"400", b"60"]).map_or(-1, Process::id);
        log!("[lxabi] lxdns spawned ALONGSIDE the browser (6 threads x 400 lookups): pid {id}");
    }
    log!(
        "[ff] Firefox is starting; handing the framebuffer to the desktop NOW. Its window appears when it commits its \
         first frame; the page probe keeps reporting on the serial log."
    );
    task::new::spawn(watch, Plan { stack_size: STACK_SIZE, ..Plan::KERNEL });
}

#[derive(Clone, Copy)]
struct Work {
    calls: u64,
    faults: u64,
    commands: u64,
    sectors: u64,
    hits: u64,
}

impl Work {
    fn so_far() -> Self {
        Self {
            calls: record::count_made(),
            faults: fault::FAULTS.load(Relaxed),
            commands: STATISTICS.commands.load(Relaxed),
            sectors: STATISTICS.sectors.load(Relaxed),
            hits: STATISTICS.hits.load(Relaxed),
        }
    }

    fn since(self, before: Self) -> Self {
        Self {
            calls: self.calls - before.calls,
            faults: self.faults - before.faults,
            commands: self.commands - before.commands,
            sectors: self.sectors - before.sectors,
            hits: self.hits - before.hits,
        }
    }
}

fn log_waiting() {
    if let Some(process) = report::largest() {
        report::log_waiting(process);
    }
}

const EVERY_S: u64 = 15;

fn wait_for_sample(is_seen: &mut bool) {
    const STEP_MS: u64 = 250;
    for _ in 0..EVERY_S * 1000 / STEP_MS {
        task::sleep_ms(STEP_MS);
        if !*is_seen && wayland::shows_page(PAGE_COLOUR) {
            *is_seen = true;
            log!("[time] PAGE ON SCREEN at {} ms since boot", timer::ms());
        }
    }
}

fn watch() {
    const SAMPLES: u64 = 80;
    const MOST_CALLS: usize = 6;
    let mut quiet_reports = 2;
    let mut is_seen = false;
    let mut before = Work::so_far();
    for sample in 1..=SAMPLES {
        wait_for_sample(&mut is_seen);
        let now = Work::so_far();
        let Work { calls, faults, commands, sectors, hits } = now.since(before);
        before = now;
        let [width, height] = wayland::largest_window();
        let (seconds, clients) = (sample * EVERY_S, wayland::counts().clients);
        log!(
            "[page] --- sample {sample}, {seconds}s: largest window {width}x{height}, {clients} Wayland client(s), \
             +{calls} syscalls, +{faults} faults"
        );
        if calls == 0 && quiet_reports > 0 {
            quiet_reports -= 1;
            log!("[page] no system call since the last sample: every Linux thread waits");
            log_waiting();
            futex::log_waiting();
            record::print_recent("the last calls before everything stopped", Of::Everyone, 24);
        }
        if let Some((process, signal)) = record::fatal_signal() {
            log!("[page] *** pid {process} CRASHED with signal {signal} -- the screen shows what it left ***");
        }
        if width >= SMALLEST_BROWSER[0] && height >= SMALLEST_BROWSER[1] {
            record::log_largest(MOST_CALLS);
            log!("[diskrate] +{commands} command(s), +{sectors} sector(s), +{hits} cache hit(s) since the last sample");
            if !wayland::report_page(PAGE_COLOUR) {
                log_waiting();
            }
        }
    }
    log!("[page] the watch has ended; the desktop keeps running");
}

pub fn start_display() -> Option<()> {
    if let Err(files::Error::Exists) | Ok(()) = files::make_directory(b"/disk2/run") {
    } else {
        log!("[wl] could not make /disk2/run");
    }
    wayland::start()
}

pub fn run_clients(options: &Options) {
    if start_display().is_none() {
        return;
    }
    start_client(options);
    if options.starts_browser() {
        show_browser(options);
    }
    if options.fftest {
        log!("[ff] running FIREFOX --version...");
        let code = run(FIREFOX, &["--version"], 1200);
        log!("[ff] firefox --version -> {code}");
    }
    let [width, height] = wayland::largest_window();
    log!("[wl] window ready: the largest is {width}x{height} -- handing over to the desktop");
    let counts = wayland::counts();
    if counts.messages < 4 {
        record::print_recent("a stalled Wayland client", Of::Everyone, 0);
    }
    log!("[wl] summary: {} client(s), {} message(s)", counts.clients, counts.messages);
}

fn log_file(name: &[u8], size: u64) {
    const BYTES_IN_A_LINE: usize = 48;
    log!("[ff] FFSHOT-PNGBEGIN {size}");
    let mut offset = 0;
    let mut line = [0; BYTES_IN_A_LINE];
    while offset < size {
        let Some(len) = files::read_at(name, offset, &mut line).ok().filter(|&len| len != 0) else {
            return log!("[ff] FFSHOT-PNGCUT at {offset}");
        };
        log!("{}", Hex(&line[..len]));
        offset += len as u64;
    }
    log!("[ff] FFSHOT-PNGEND {offset}");
}

struct Hex<'a>(&'a [u8]);

impl core::fmt::Display for Hex<'_> {
    fn fmt(&self, out: &mut core::fmt::Formatter) -> core::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(out, "{byte:02x}"))
    }
}

pub fn save_picture_of_page() {
    const PICTURE: &[u8] = b"/disk2/tmp/ffshot.png";
    const ARGUMENTS: [&str; 8] = [
        "--headless",
        "--no-remote",
        "--new-instance",
        "--screenshot",
        "/tmp/ffshot.png",
        "--window-size",
        "400,300",
        "file:///ffpage.html",
    ];
    log!("[ff] FIREFOX HEADLESS: rendering a page to /tmp/ffshot.png...");
    let code = run(FIREFOX, &ARGUMENTS, 1500);
    log!("[ff] firefox --screenshot -> {code}");
    let mut start = [0; 8];
    let size = files::status(PICTURE, true).map_or(0, |(status, _)| status.size);
    if size == 0 || files::read_at(PICTURE, 0, &mut start).is_err() {
        return log!("[ff] FFSHOT: no PNG was written");
    }
    log!("[ff] FFSHOT: {size} bytes, first 8 = {} (want 89504e47)", Hex(&start));
    log_file(PICTURE, size);
}
