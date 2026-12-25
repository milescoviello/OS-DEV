#![no_std]
#![no_main]

use ulib::Color::*;
use ulib::keys::{ESCAPE, poll_key};
use ulib::sound::beep;
use ulib::{clear, print, set_color, sleep_ms};

const MIDDLE_OCTAVE: u32 = 4;
const KEYS: &[u8; 13] = b"awsedftgyhujk";
const NOTES: [(&str, u32); KEYS.len()] = [
    ("C", 262),
    ("C#", 277),
    ("D", 294),
    ("D#", 311),
    ("E", 330),
    ("F", 349),
    ("F#", 370),
    ("G", 392),
    ("G#", 415),
    ("A", 440),
    ("A#", 466),
    ("B", 494),
    ("C", 523),
];

fn hertz(note: usize, octave: u32) -> u32 {
    (NOTES[note].1 << octave) >> MIDDLE_OCTAVE
}

fn show(octave: u32, last: Option<usize>) {
    clear();
    print!(in Cyan, "   OS-DEV Piano\n\n");
    print!(in Grey, "   Playing:  ");
    if let Some(note) = last {
        let octave_of_note = octave + u32::from(note == NOTES.len() - 1);
        print!(in Yellow, " {}{octave_of_note}  ({} Hz)\n", NOTES[note].0, hertz(note, octave));
    } else {
        print!("- press a key -\n");
    }
    print!("\n");
    print!(in White, "   white:  a s d f g h j k\n");
    print!(in Cyan, "   black:   w e   t y u\n");
    print!(in Grey, "          C D E F G A B C\n\n");
    print!("   z / x : octave down / up   (octave {octave})\n   q : quit\n");
    set_color(Green);
}

fn run() {
    let mut octave = MIDDLE_OCTAVE;
    let mut last = None;
    show(octave, last);
    loop {
        let Some(key) = poll_key() else {
            sleep_ms(15);
            continue;
        };
        match key {
            b'q' | ESCAPE => return,
            b'z' => octave = (octave - 1).max(2),
            b'x' => octave = (octave + 1).min(6),
            _ => {
                if let Some(note) = KEYS.iter().position(|&other| other == key) {
                    last = Some(note);
                    show(octave, last);
                    beep(hertz(note, octave), 180);
                }
                continue;
            }
        }
        show(octave, last);
    }
}

ulib::main!(run);
