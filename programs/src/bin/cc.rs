#![no_std]
#![no_main]

use compiler::{Machine, compile};
use ulib::console::{read_line, write};
use ulib::{files, print, program};

const MOST_BYTES: usize = 1 << 20;

fn build_and_run(name: &[u8]) -> i32 {
    let Some(source) = files::read_start(name, MOST_BYTES).filter(|source| !source.is_empty()) else {
        print!("cc: cannot read ");
        write(name);
        print!("\n");
        return 1;
    };
    let result = match compile(&source) {
        Ok(program) => Machine::new(program).and_then(|mut machine| machine.run(&mut write)),
        Err(error) => {
            print!("{}: {}\n", error.line, error.what);
            return 1;
        }
    };
    match result {
        Ok(ending) => {
            print!("[program exited with {}, {} VM cycles]\n", ending.code, ending.cycles);
            ending.code as i32
        }
        Err(fault) => {
            print!("cc: {fault}\n");
            1
        }
    }
}

fn run() -> i32 {
    let name = program::argument();
    if name.is_empty() {
        print!("usage: cc <file.c>  (compile + run a C program)\n");
        return 1;
    }
    let code = build_and_run(&name);
    print!("\n[press a key to close]\n");
    read_line(&mut [0; 8]);
    code
}

ulib::main!(run);
