use alloc::vec::Vec;
use core::ffi::c_int;

use crate::log;
use crate::processes::run::run_linux;

pub struct Step {
    does: &'static str,
    path: &'static str,
    arguments: &'static [&'static str],
    most_s: u64,
    result: &'static str,
}

pub fn run(path: &str, arguments: &[&'static str], most_s: u64) -> c_int {
    let arguments: Vec<&[u8]> = arguments.iter().map(|argument| argument.as_bytes()).collect();
    run_linux(path.as_bytes(), &arguments, most_s * 1000)
}

impl Step {
    pub const fn new(
        does: &'static str,
        path: &'static str,
        arguments: &'static [&'static str],
        most_s: u64,
        result: &'static str,
    ) -> Self {
        Self { does, path, arguments, most_s, result }
    }

    pub fn run(&self, tag: &str) -> c_int {
        log!("[{tag}] {}...", self.does);
        let code = run(self.path, self.arguments, self.most_s);
        log!("[{tag}] {} -> {code}", self.result);
        code
    }
}

pub fn run_all(tag: &str, steps: &[Step]) {
    for step in steps {
        step.run(tag);
    }
}

/// One program holds all probes and gets the name of the one to run.
pub fn probe(name: &'static str, arguments: &[&'static str]) -> c_int {
    const LONGEST_S: u64 = 900;
    let arguments: Vec<&str> = [name].into_iter().chain(arguments.iter().copied()).collect();
    let code = run("/disk2/lxprobes", &arguments, LONGEST_S);
    log!("[lxabi] {name} exit -> {code}");
    code
}
