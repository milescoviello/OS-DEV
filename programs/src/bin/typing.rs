#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::*;
use ulib::keys::{ESCAPE, wait_for_key};
use ulib::score::Score;
use ulib::time::seconds_today;
use ulib::{clear, print, set_color};

const SENTENCES: [&str; 5] = [
    "the quick brown fox jumps lazily",
    "pack my box with five dozen jugs",
    "how quickly daft zebras can jump",
    "five boxing wizards jump quickly",
    "sphinx of black quartz judge vow",
];
const SECONDS_A_DAY: i32 = 86_400;

struct Outcome {
    words_a_minute: u32,
    percent: u32,
}

struct Round {
    number: usize,
    sentence: &'static str,
    typed: Vec<bool>,
    start: Option<i32>,
    outcome: Option<Outcome>,
}

impl Round {
    fn new(number: usize) -> Self {
        let sentence = SENTENCES[number % SENTENCES.len()];
        Self { number, sentence, typed: Vec::with_capacity(sentence.len()), start: None, outcome: None }
    }

    fn press(&mut self, key: u8, best: &mut Score) {
        const LETTERS_A_WORD: u32 = 5;
        let start = *self.start.get_or_insert_with(seconds_today);
        self.typed.push(self.sentence.as_bytes()[self.typed.len()] == key);
        if self.typed.len() < self.sentence.len() {
            return;
        }
        let seconds = seconds_today() - start;
        let seconds = if seconds < 0 { seconds + SECONDS_A_DAY } else { seconds.max(1) };
        let correct = self.typed.iter().filter(|&&is_correct| is_correct).count() as u32;
        let words_a_minute = correct * (60 / LETTERS_A_WORD) / seconds.unsigned_abs();
        let percent = correct * 100 / self.sentence.len() as u32;
        if percent >= 90 {
            best.raise_to(words_a_minute);
        }
        self.outcome = Some(Outcome { words_a_minute, percent });
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "\n  Typing Test");
        print!(in Green, "    round {}    best ", self.number + 1);
        print!(in Yellow, "{} wpm", best.best);
        print!(in Green, "\n\n  target:\n  ");
        print!(in Grey, "{}", self.sentence);
        print!(in Green, "\n\n  you:\n  ");
        for (index, letter) in self.sentence.chars().enumerate() {
            match self.typed.get(index) {
                Some(is_correct) => {
                    set_color(if *is_correct { White } else { Red });
                    print!("{letter}");
                }
                None if index == self.typed.len() => print!(in Yellow, "_"),
                None => print!(in Grey, "."),
            }
        }
        print!(in Green, "\n\n  ");
        if let Some(Outcome { words_a_minute, percent }) = self.outcome {
            print!(in Red, "done!  ");
            print!(in Green, "WPM ");
            print!(in Yellow, "{words_a_minute}");
            print!(in Green, "   accuracy ");
            print!(in Yellow, "{percent}%");
            print!(in Green, "\n  SPACE = next sentence");
        } else {
            print!("type it!   (no backspace, Esc quits)");
        }
        print!("\n");
    }
}

fn run() {
    let mut best = Score::load("TYPING.HI");
    let mut round = Round::new(0);
    round.show(&best);
    loop {
        match wait_for_key() {
            ESCAPE => return,
            b' ' if round.outcome.is_some() => round = Round::new(round.number + 1),
            key @ b' '..=b'~' if round.outcome.is_none() => round.press(key, &mut best),
            _ => continue,
        }
        round.show(&best);
    }
}

ulib::main!(run);
