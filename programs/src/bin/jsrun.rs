#![no_std]
#![no_main]

extern crate alloc;

use js::{Engine, Host};
use ulib::console::write;
use ulib::time::{self, Date, Time};
use ulib::{files, print, process, uptime_ms};

const DEMO: &str = "print('from-scratch JavaScript engine, now running in RING 3 (not the kernel):');
print('');
function fib(n){ return n < 2 ? n : fib(n-1) + fib(n-2); }
var s = 'fib(0..11): '; for (var i = 0; i < 12; i++) s += fib(i) + ' '; print(s);
var a = [5,3,8,1,9,2]; a.sort((x,y) => x - y);
print('sort+reduce: ' + JSON.stringify(a) + ' sum=' + a.reduce((p,c) => p + c, 0));
print('map/filter:  ' + [1,2,3,4,5,6].map(x => x*x).filter(x => x % 2 == 0).join(','));
class Pt { constructor(x,y){ this.x = x; this.y = y; } toString(){ return '(' + this.x + ',' + this.y + ')'; } }
print('class:       ' + new Pt(3,4));
print('Math/JSON:   sqrt2=' + Math.sqrt(2).toFixed(5) + ' obj=' + JSON.stringify({os:'OS-DEV', ring:3}));
";

struct Machine;

impl Host for Machine {
    fn clock(&mut self) -> [i64; 6] {
        let (Date { year, month, day }, Time { hour, minute, second }) = time::now();
        [year, month, day, hour, minute, second].map(i64::from)
    }

    fn random_seed(&mut self) -> u64 {
        let mut seed = [0; 8];
        if process::fill_with_random(&mut seed) { u64::from_le_bytes(seed) } else { uptime_ms() }
    }
}

fn run() -> i32 {
    const MEMORY: usize = 16 << 20;
    const LONGEST_SCRIPT: usize = (200 << 10) - 1;
    const LONGEST_OUTPUT: usize = (256 << 10) - 2;
    process::promise_only("stdio rpath wpath");
    let script = files::read_start("JSIN.JS", LONGEST_SCRIPT).filter(|script| !script.is_empty());
    let source = script.as_deref().unwrap_or(DEMO.as_bytes());
    let outcome = Engine::new(Machine, MEMORY).run(source, LONGEST_OUTPUT);
    write(&outcome.output);
    print!("\n");
    files::write("JSOUT.TXT", &outcome.output);
    outcome.failed.into()
}

ulib::main!(run);
