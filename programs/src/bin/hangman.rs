#![no_std]
#![no_main]

use ulib::Color::*;
use ulib::keys::{ESCAPE, wait_for_key};
use ulib::{Random, clear, print, set_color};

const WORDS: [&str; 20] = [
    "planet", "crystal", "desktop", "keyboard", "compiler", "network", "penguin", "diamond", "octopus", "rainbow",
    "library", "machine", "quantum", "gravity", "voyager", "kernel", "pixel", "syntax", "cascade", "triangle",
];
const LETTERS: usize = 26;
const MOST_WRONG: usize = 6;
const START: u32 = 5381;

struct Game {
    word: &'static str,
    is_tried: [bool; LETTERS],
}

impl Game {
    fn new(random: &mut Random) -> Self {
        Self { word: WORDS[random.below(WORDS.len() as u32) as usize], is_tried: [false; LETTERS] }
    }

    fn tried(&self) -> impl Iterator<Item = char> {
        ('a'..='z').zip(self.is_tried).filter(|(_, is_tried)| *is_tried).map(|(letter, _)| letter)
    }

    fn wrong(&self) -> usize {
        self.tried().filter(|&letter| !self.word.contains(letter)).count()
    }

    fn has_lost(&self) -> bool {
        self.wrong() == MOST_WRONG
    }

    fn has_won(&self) -> bool {
        self.word.chars().all(|letter| self.tried().any(|tried| tried == letter))
    }

    fn is_over(&self) -> bool {
        self.has_lost() || self.has_won()
    }

    fn show_gallows(&self) {
        let part = |number: usize, name: char| if self.wrong() >= number { name } else { ' ' };
        let (wood, head) = if self.has_lost() { (Red, Red) } else { (Grey, Yellow) };
        set_color(wood);
        print!("   +---+\n   |   ");
        set_color(head);
        print!("{}\n", part(1, 'O'));
        set_color(wood);
        print!("   |  {}{}{}\n", part(3, '/'), part(2, '|'), part(4, '\\'));
        print!("   |  {} {}\n   |\n  =+==\n\n", part(5, '/'), part(6, '\\'));
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "  Hangman\n\n");
        self.show_gallows();
        set_color(match (self.has_won(), self.has_lost()) {
            (true, _) => Lime,
            (_, true) => Red,
            _ => Yellow,
        });
        print!("  ");
        for letter in self.word.chars() {
            let is_shown = self.is_over() || self.tried().any(|tried| tried == letter);
            print!("{} ", if is_shown { letter.to_ascii_uppercase() } else { '_' });
        }
        print!("\n\n");
        print!(in Grey, "  tried: ");
        self.tried().for_each(|letter| print!("{letter} "));
        print!("\n  guesses left: {}\n\n", MOST_WRONG - self.wrong());
        if self.has_won() {
            print!(in Lime, "  ** you got it! **  n=new q=quit\n");
        } else if self.has_lost() {
            print!(in Red, "  ** out of guesses **  n=new q=quit\n");
        } else {
            print!("  type a letter   n=new  q=quit\n");
        }
        set_color(Green);
    }
}

fn run() {
    let mut random = Random::from_time(START);
    let mut game = Game::new(&mut random);
    game.show();
    loop {
        match wait_for_key() {
            b'q' | ESCAPE => return,
            b'n' => game = Game::new(&mut random),
            key if key.is_ascii_alphabetic() && !game.is_over() => {
                let is_tried = &mut game.is_tried[usize::from(key.to_ascii_lowercase() - b'a')];
                if core::mem::replace(is_tried, true) {
                    continue;
                }
            }
            _ => continue,
        }
        game.show();
    }
}

ulib::main!(run);
