#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use documents::json::{Formatted, Layout, format};
use programs::pager::Pager;
use ulib::Color::{self, *};
use ulib::console::{print_cells, write};
use ulib::keys::ESCAPE;
use ulib::{clear, files, poll_key, print, program, set_color, sleep_ms};

const DEMO: &[u8] = br#"{"name":"OS-DEV","kind":"from-scratch x86_64 OS","milestone":1703,"features":["kernel","TLS 1.3","JS engine","browser","spreadsheet","graphing calc","paint"],"stats":{"apps":93,"testSuites":73,"selfHosted":true},"note":"validated + pretty-printed by our own JSON engine","nested":[[1,2],[3,[4,5]]]}"#;

fn colored(line: &[u8]) -> impl Iterator<Item = (u8, Color)> {
    let mut is_in_string = false;
    let mut is_escaped = false;
    line.iter().map(move |&byte| {
        let color = match byte {
            _ if is_in_string => Teal,
            b'"' => Teal,
            b'{' | b'}' | b'[' | b']' | b':' | b',' => Grey,
            b'0'..=b'9' | b'-' => Cyan,
            b'a'..=b'z' => Yellow,
            _ => White,
        };
        if byte == b'"' && !is_escaped {
            is_in_string = !is_in_string;
        }
        is_escaped = is_in_string && byte == b'\\' && !is_escaped;
        (byte, color)
    })
}

struct Viewer {
    name: Vec<u8>,
    source: Option<Vec<u8>>,
    layout: Layout,
    formatted: Formatted,
    pager: Pager,
    message: Option<&'static str>,
}

impl Viewer {
    fn format(&mut self) {
        self.formatted = format(self.source.as_deref().unwrap_or_default(), self.layout);
    }

    fn lines(&self) -> impl Iterator<Item = &[u8]> {
        self.formatted.text.split(|&byte| byte == b'\n')
    }

    fn show(&self) {
        clear();
        print!(in Cyan, " json ");
        print!(in White, "");
        write(if self.name.is_empty() { b"(demo)" } else { &self.name });
        match (&self.source, self.formatted.error_at) {
            (None, _) => print!(in Red, "  file not found"),
            (_, Some(at)) => print!(in Red, "  INVALID  syntax error @ offset {at}"),
            _ => {
                print!(in Teal, "  valid");
                print!(in Grey, "  ({} lines)", self.lines().count());
                let is_compact = self.layout == Layout::Compact;
                print!(in Yellow, "{}", if is_compact { "  [minified]" } else { "  [pretty]" });
            }
        }
        if let Some(message) = self.message {
            print!(in Teal, "  {message}");
        }
        print!(in Green, "\n");
        if self.source.is_none() {
            print!("\n  could not read ");
            write(&self.name);
            return print!("\n");
        }
        for line in self.lines().skip(self.pager.top).take(self.pager.rows) {
            print_cells(colored(line));
            print!(in Green, "\n");
        }
        print!("\n");
        set_color(Grey);
        if self.formatted.error_at.is_some() {
            print!(" (showing the valid prefix)  ");
        }
        print!(" up/dn scroll  m:pretty/minify  s:save JSON.OUT  Esc quit");
        set_color(Green);
    }

    fn press(&mut self, key: u8) -> bool {
        let lines = if self.source.is_some() { self.lines().count() } else { 0 };
        self.message = match key {
            b'm' if self.source.is_some() => {
                self.layout = if self.layout == Layout::Compact { Layout::Indented } else { Layout::Compact };
                self.pager.top = 0;
                self.format();
                None
            }
            b's' if self.source.is_some() => {
                let is_saved = files::write("JSON.OUT", &self.formatted.text);
                Some(if is_saved { "saved JSON.OUT" } else { "save failed" })
            }
            b'm' | b's' => None,
            key if self.pager.press(key, lines) => None,
            _ => return false,
        };
        true
    }
}

fn run() {
    const MOST_BYTES: usize = 16_383;
    let mut room = [0; 63];
    let (name, source): (&[u8], _) = match &*program::argument(&mut room) {
        [] | b"demo" => (b"", Some(DEMO.into())),
        name => (name, files::read_start(name, MOST_BYTES)),
    };
    let mut viewer = Viewer {
        name: name.into(),
        source,
        layout: Layout::Indented,
        formatted: Formatted { text: Vec::new(), error_at: None },
        pager: Pager::new(21),
        message: None,
    };
    viewer.format();
    viewer.show();
    loop {
        match poll_key() {
            Some(ESCAPE | b'q') => return clear(),
            Some(key) if viewer.press(key) => viewer.show(),
            Some(_) => {}
            None => sleep_ms(15),
        }
    }
}

ulib::main!(run);
