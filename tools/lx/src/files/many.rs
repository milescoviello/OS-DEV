use std::fs::File;
use std::io::pipe;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::{Arc, Barrier};
use std::thread::{Builder, spawn};

use crate::linux::memory_file;
use crate::report::Report;
use crate::waits::raw_call;

type Open = Vec<OwnedFd>;
type Kind = (&'static str, usize, fn() -> Option<Open>);

fn call(number: i64, arguments: [usize; 2]) -> Option<Open> {
    let file = raw_call(number, [arguments[0], arguments[1], 0, 0]).ok()?;
    // SAFETY: the call returned a new descriptor, which belongs to nobody else.
    Some(vec![unsafe { OwnedFd::from_raw_fd(file) }])
}

const KINDS: [Kind; 13] = [
    ("files", 900, || Some(vec![File::open("/proc/self/exe").ok()?.into()])),
    ("directories", 900, || Some(vec![File::open("/tmp").ok()?.into()])),
    ("pipes", 450, || pipe().ok().map(|(reader, writer)| vec![reader.into(), writer.into()])),
    ("pairs of local sockets", 450, || UnixStream::pair().ok().map(|(a, b)| vec![a.into(), b.into()])),
    ("counters of events", 900, || call(290, [0, 0])),
    ("lists of events", 900, || call(291, [0, 0])),
    ("timers", 900, || call(283, [1, 0])),
    ("files in memory", 900, || memory_file("many", 0).ok().map(|file| vec![file])),
    ("watchers of files", 100, || call(294, [0, 0])),
    ("sockets of TCP", 900, || call(41, [2, 1])),
    ("servers of TCP", 450, || Some(vec![TcpListener::bind("127.0.0.1:0").ok()?.into()])),
    ("sockets of UDP", 450, || Some(vec![UdpSocket::bind("127.0.0.1:0").ok()?.into()])),
    ("connections", 300, || {
        let server = TcpListener::bind("127.0.0.1:0").ok()?;
        let client = TcpStream::connect(server.local_addr().ok()?).ok()?;
        Some(vec![client.into(), server.accept().ok()?.0.into()])
    }),
];

fn check_threads(report: &mut Report) {
    const COUNT: usize = 300;
    let all = Arc::new(Barrier::new(COUNT + 1));
    let threads: Vec<_> = (0..COUNT)
        .filter_map(|_| {
            let all = all.clone();
            Builder::new().stack_size(64 << 10).spawn(move || _ = all.wait()).ok()
        })
        .collect();
    let started = threads.len();
    (started..COUNT).for_each(|_| {
        _ = spawn({
            let all = all.clone();
            move || all.wait()
        })
    });
    if started == COUNT {
        all.wait();
        threads.into_iter().for_each(|thread| thread.join().expect("a thread"));
    }
    report.check_eq(started, COUNT, "threads");
}

fn check_processes(report: &mut Report) {
    const COUNT: usize = 100;
    let waiting =
        || Command::new("/proc/self/exe").arg("lxwaiting").stdin(Stdio::piped()).stdout(Stdio::null()).spawn();
    let children: Vec<_> = (0..COUNT).filter_map(|_| waiting().ok()).collect();
    report.check_eq(children.len(), COUNT, "processes");
    let failed: Vec<_> = children
        .into_iter()
        .filter_map(|mut child| {
            drop(child.stdin.take());
            child.wait().ok().filter(|status| !status.success())
        })
        .collect();
    report.check_eq(failed, Vec::<std::process::ExitStatus>::new(), "...which end well");
}

pub fn lxwaiting(_: &[String]) -> i32 {
    i32::from(std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).is_err())
}

pub fn lxmany(_: &[String]) -> i32 {
    let mut report = Report::new("LXMANY");
    for turn in ["", " once more"] {
        for (name, count, open) in KINDS {
            let all: Vec<Open> = std::iter::repeat_with(open).take(count).map_while(|open| open).collect();
            report.check_eq(all.len(), count, format_args!("{name}{turn}"));
        }
        check_threads(&mut report);
        check_processes(&mut report);
    }
    report.finish()
}
