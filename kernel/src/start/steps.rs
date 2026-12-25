use alloc::vec::Vec;
use core::ffi::c_int;

use crate::log;
use crate::processes::{run::run_linux, start};

pub struct Step {
    does: &'static str,
    path: &'static str,
    arguments: &'static [&'static str],
    most_s: u64,
    result: &'static str,
}

fn bytes(arguments: &[&'static str]) -> Vec<&'static [u8]> {
    arguments.iter().map(|argument| argument.as_bytes()).collect()
}

pub fn run(path: &str, arguments: &[&'static str], most_s: u64) -> c_int {
    run_linux(path.as_bytes(), &bytes(arguments), most_s * 1000)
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

pub struct Probe {
    does: &'static str,
    path: &'static str,
    most_s: Option<u64>,
}

impl Probe {
    pub const fn new(does: &'static str, path: &'static str, most_s: u64) -> Self {
        Self { does, path, most_s: Some(most_s) }
    }

    pub const fn beside_the_others(does: &'static str, path: &'static str) -> Self {
        Self { does, path, most_s: None }
    }

    pub fn run_with(&self, arguments: &[&'static str]) {
        log!("[lxabi] launching {}...", self.does);
        let Some(most_s) = self.most_s else {
            start::linux(self.path.as_bytes(), &bytes(arguments));
            return;
        };
        let code = run(self.path, arguments, most_s);
        let name = self.path.rsplit('/').next().unwrap_or_default();
        log!("[lxabi] {} exit -> {code}", name.to_ascii_uppercase());
    }

    pub fn run(&self) {
        self.run_with(&[]);
    }
}
