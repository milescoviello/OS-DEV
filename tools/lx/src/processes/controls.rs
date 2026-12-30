use std::io::{Read, Write, pipe};
use std::time::Duration;

use crate::linux::Ending::Exit;
use crate::linux::*;
use crate::report::Report;
use crate::waits::raw_call;

const ADOPT: usize = 36;
const ADOPTS: usize = 37;

fn control(what: usize, value: usize) -> Result<i32, i32> {
    const PRCTL: i64 = 157;
    raw_call(PRCTL, [what, value, 0, 0])
}

fn parent() -> i32 {
    const PARENT: i64 = 110;
    raw_call(PARENT, [0; 4]).expect("getppid")
}

fn check_values(report: &mut Report) {
    for (set, get, before, new, what) in [
        (4, 3, 1, 0, "a program can keep others out of its memory"),
        (29, 30, 50_000, 60_000, "a thread can allow its timers to be late"),
        (41, 42, 0, 1, "a program can do without huge pages"),
    ] {
        let found = [control(get, 0), control(set, new), control(get, 0), control(set, before), control(get, 0)];
        let wanted = [before as i32, 0, new as i32, 0, before as i32].map(Ok);
        report.check_eq(found, wanted, what);
    }
    let child = in_child(|| {
        control(29, 70_000).expect("prctl");
        in_child(|| i32::from(control(30, 0) != Ok(70_000))).wait();
        i32::from(control(29, 0) != Ok(0) || control(30, 0) != Ok(50_000)) * 2
    });
    report.check_eq(child.wait(), Exit(0), "...and 0 stands for the usual time");
    report.check_eq([control(31, 0), control(32, 0)], [Ok(0); 2], "counters that nobody started can be stopped");
}

fn check_orphans(report: &mut Report) {
    let mut adopts = -1;
    let ask = |adopts: &mut i32| control(ADOPTS, (&raw mut *adopts).addr());
    report.check_eq((ask(&mut adopts), adopts), (Ok(0), 0), "a program does not adopt orphans by itself");
    let child = in_child(|| {
        control(ADOPT, 1).expect("prctl");
        let own = std::process::id() as i32;
        let (mut reader, writer) = pipe().expect("a pipe");
        let (mut start, go) = pipe().expect("a pipe");
        let middle = in_child(|| {
            in_child(|| {
                start.read_exact(&mut [0]).expect("the pipe");
                (&writer).write_all(&parent().to_ne_bytes()).expect("the pipe");
                7
            });
            0
        });
        if middle.wait() != Exit(0) {
            return 1;
        }
        std::thread::sleep(Duration::from_millis(20));
        (&go).write_all(&[1]).expect("the pipe");
        let mut found = [0; 4];
        reader.read_exact(&mut found).expect("the pipe");
        let mut status = 0_i32;
        const WAIT: i64 = 61;
        const ANY: usize = usize::MAX;
        let waited = raw_call(WAIT, [ANY, (&raw mut status).addr(), 0, 0]);
        i32::from(i32::from_ne_bytes(found) != own) * 2 + i32::from(waited.is_err() || status != 7 << 8) * 4
    });
    report.check_eq(child.wait(), Exit(0), "one that does gets the children of its children, and their results");
}

pub fn lxcontrols(_: &[String]) -> i32 {
    let mut report = Report::new("LXCONTROLS");
    check_values(&mut report);
    check_orphans(&mut report);
    report.finish()
}
