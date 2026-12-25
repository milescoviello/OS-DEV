#![no_std]
#![no_main]

use ulib::console::write;
use ulib::keys::ESCAPE;
use ulib::{clear, poll_key, print, process, set_color, sleep_ms, time};

fn run() {
    while !matches!(poll_key(), Some(b'q' | b'Q' | ESCAPE)) {
        let mut room = [0; 24];
        let now = time::text(&mut room);
        let (date, time) = now.split_at(now.len().min(10));
        clear();
        print!(in Cyan, "  == OS-DEV Clock ==\n\n");
        print!(in Grey, "  Date   ");
        print!(in White, "");
        write(date);
        print!(in Grey, "\n  Time   ");
        print!(in Yellow, "");
        write(time.trim_ascii_start());
        print!(in Lime, "\n\n");
        write(process::system_information(&mut [0; 127]));
        set_color(ulib::Color::Green);
        sleep_ms(1000);
    }
}

ulib::main!(run);
