#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use documents::diff::{Kind, Line, compare, to_patch};
use programs::pager::Pager;
use ulib::Color::*;
use ulib::console::write;
use ulib::keys::ESCAPE;
use ulib::{clear, files, poll_key, print, program, set_color, sleep_ms};

const LONGEST_NAME: usize = 63;
const DEMO: [&[u8]; 2] = [
    b"OS-DEV apps\n- kernel\n- TLS 1.3\n- JS engine\n- spreadsheet\n- paint (ASCII art)\n- calc\nthe end\n",
    b"OS-DEV apps\n- kernel\n- TLS 1.3\n- JS engine\n- spreadsheet\n- graphing calculator\n\
      - paint (gfx, with tools)\n- JSON viewer\n- regex tester\n- calc\nthe end\n",
];

fn load(name: &[u8], demo: &[u8]) -> Vec<u8> {
    const MOST_BYTES: usize = 32_767;
    if name.is_empty() { demo.into() } else { files::read_start(name, MOST_BYTES).unwrap_or_default() }
}

fn name_or<'a>(name: &'a [u8], other: &'a [u8]) -> &'a [u8] {
    if name.is_empty() { other } else { name }
}

fn show(names: [&[u8]; 2], changes: &[Line], pager: &Pager, message: Option<&str>) {
    const WIDTH: usize = 76;
    let count = |kind| changes.iter().filter(|line| line.kind == kind).count();
    clear();
    print!(in Cyan, " diff ");
    print!(in White, "");
    write(name_or(names[0], b"(demo before)"));
    print!(in Grey, "  ->  ");
    print!(in White, "");
    write(name_or(names[1], b"(demo after)"));
    print!(in Teal, "   +{}", count(Kind::Added));
    print!(in Red, " -{}", count(Kind::Removed));
    print!(in Green, "\n");
    for index in pager.shown() {
        if let Some(line) = changes.get(index) {
            let (mark, text) = match line.kind {
                Kind::Same => (Grey, Orange),
                Kind::Removed => (Red, Red),
                Kind::Added => (Teal, Teal),
            };
            set_color(mark);
            write(&[line.kind.mark(), b' ']);
            set_color(text);
            write(&line.text[..line.text.len().min(WIDTH)]);
        }
        print!(in Green, "\n");
    }
    if let Some(message) = message {
        print!(in Teal, " {message}");
        print!(in Grey, "  ");
    }
    print!(in Grey, " up/dn scroll  s:save patch  Esc quit   ({} diff lines)", changes.len());
    set_color(Green);
}

fn run() {
    let mut room = [0; 159];
    let argument: &[u8] = match &*program::argument(&mut room) {
        b"demo" => b"",
        argument => argument,
    };
    let first = argument.iter().position(|&byte| byte == b' ').unwrap_or(argument.len());
    let (before, after) = argument.split_at(first);
    let names = [before, after.trim_ascii_start()].map(|name| &name[..name.len().min(LONGEST_NAME)]);
    let texts = [load(names[0], DEMO[0]), load(names[1], DEMO[1])];
    let changes = compare(&texts[0], &texts[1]);
    let mut pager = Pager::new(20);
    let mut message = None;
    show(names, &changes, &pager, message);
    loop {
        match poll_key() {
            Some(ESCAPE | b'q') => return clear(),
            Some(b's') => {
                let patch = to_patch(&changes, [name_or(names[0], b"a"), name_or(names[1], b"b")]);
                message = Some(if patch.is_empty() {
                    "no differences to save"
                } else if files::write("DIFF.PATCH", &patch) {
                    "saved DIFF.PATCH"
                } else {
                    "save failed"
                });
            }
            Some(key) if pager.press(key, changes.len()) => message = None,
            Some(_) => continue,
            None => {
                sleep_ms(15);
                continue;
            }
        }
        show(names, &changes, &pager, message);
    }
}

ulib::main!(run);
