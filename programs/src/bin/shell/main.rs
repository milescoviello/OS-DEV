#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::*;
use ulib::console::read_line;
use ulib::{print, set_color, system};

mod commands;
mod flow;
mod line;
mod state;
mod words;

use state::{Shell, say};

const LONGEST_LINE: usize = 1024;

fn prompt(shell: &mut Shell) {
    let mut room = [0; 64];
    let is_known = system::host_name(&mut room).is_some();
    let name = room.split(|&byte| byte == 0).next().filter(|name| is_known && !name.is_empty()).unwrap_or(b"osdev");
    shell.write_in(Cyan, name);
    shell.write_in(Grey, ":");
    let directory = shell.directory.clone();
    shell.write_in(Blue, directory);
    say!(shell, "$ ");
}

fn run() -> i32 {
    print!("\n");
    set_color(Cyan);
    print!("  OS-DEV shell v0.1");
    set_color(Grey);
    print!(" - running in userspace (ring 3)\n  type ");
    set_color(Yellow);
    print!("'help'");
    set_color(Grey);
    print!(" for commands\n\n");
    set_color(Green);
    let mut shell = Shell { directory: b"/".to_vec(), ..Shell::default() };
    shell.run_file(b".SHRC", true);
    shell.status = 0;
    let mut last = Vec::new();
    let mut room = [0; LONGEST_LINE];
    loop {
        prompt(&mut shell);
        let mut line = read_line(&mut room).to_vec();
        if line.starts_with(b"!!") {
            if last.is_empty() {
                print!("!!: no previous command\n");
                continue;
            }
            line.splice(..2, last.iter().copied());
            say!(shell, line, "\n");
        }
        if line.iter().any(|&byte| byte != b' ') {
            last.clone_from(&line);
        }
        if shell.run_input(&line) {
            return 0;
        }
        shell.reset_flow();
    }
}

ulib::main!(run);
