#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use ulib::Color::{self, *};
use ulib::keys::{BACK, DELETE, ENTER, ESCAPE, poll_key};
use ulib::{Random, clear, print, set_color, sleep_ms};

const LETTERS: usize = 5;
const ROWS: usize = 6;
const SEED: u32 = 0x2545_F491;
const HELP: &str = "type a word, Enter submits";
const WORDS: [&[u8; LETTERS]; 119] = [
    b"apple", b"beach", b"brain", b"bread", b"brick", b"brush", b"chair", b"chest", b"chord", b"click", b"clock",
    b"cloud", b"crane", b"crisp", b"crown", b"dance", b"dream", b"drink", b"earth", b"flame", b"flask", b"fleet",
    b"flute", b"frost", b"ghost", b"glass", b"globe", b"grape", b"grass", b"green", b"heart", b"honey", b"house",
    b"ivory", b"joker", b"juice", b"knife", b"label", b"lemon", b"light", b"lunar", b"maple", b"march", b"medal",
    b"money", b"mouse", b"music", b"night", b"noble", b"ocean", b"olive", b"paint", b"panel", b"pearl", b"phone",
    b"piano", b"pilot", b"plant", b"plate", b"poker", b"pride", b"prime", b"prize", b"proof", b"proud", b"queen",
    b"quiet", b"quill", b"quilt", b"radio", b"raven", b"river", b"robot", b"royal", b"sugar", b"saint", b"scale",
    b"scout", b"shark", b"sheep", b"shine", b"shore", b"sight", b"silk\0", b"skate", b"sleep", b"slice", b"smile",
    b"smoke", b"snail", b"snake", b"solar", b"sound", b"space", b"spark", b"spice", b"spine", b"spoon", b"stone",
    b"storm", b"story", b"sweet", b"table", b"tiger", b"toast", b"tower", b"train", b"treat", b"trend", b"trout",
    b"tulip", b"vivid", b"vocal", b"wagon", b"whale", b"wheat", b"witch", b"world", b"zebra",
];

type Word = [u8; LETTERS];

struct Game {
    answer: &'static Word,
    guesses: Vec<Word>,
    typed: Vec<u8>,
    message: &'static str,
}

fn marks(answer: &Word, guess: &Word) -> [Color; LETTERS] {
    let mut colors: [Color; LETTERS] =
        core::array::from_fn(|index| if guess[index] == answer[index] { Green } else { Grey });
    let mut is_used = colors.map(|color| color == Green);
    for index in 0..LETTERS {
        let other = (0..LETTERS).find(|&other| !is_used[other] && guess[index] == answer[other]);
        if let Some(other) = other.filter(|_| colors[index] != Green) {
            (colors[index], is_used[other]) = (Yellow, true);
        }
    }
    colors
}

fn name(letter: u8) -> char {
    char::from(letter.to_ascii_uppercase())
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let answer = WORDS[random.below(WORDS.len() as u32) as usize];
        Self { answer, guesses: Vec::new(), typed: Vec::new(), message: HELP }
    }

    fn has_won(&self) -> bool {
        self.guesses.last() == Some(self.answer)
    }

    fn is_over(&self) -> bool {
        self.has_won() || self.guesses.len() == ROWS
    }

    fn submit(&mut self) {
        let Ok(guess) = Word::try_from(self.typed.as_slice()) else {
            self.message = "not enough letters";
            return;
        };
        self.guesses.push(guess);
        self.typed.clear();
        self.message = HELP;
    }

    fn show_row(&self, row: usize) {
        if let Some(guess) = self.guesses.get(row) {
            for (&letter, color) in guess.iter().zip(marks(self.answer, guess)) {
                set_color(color);
                print!("{} ", name(letter));
            }
        } else if row == self.guesses.len() && !self.is_over() {
            set_color(White);
            (0..LETTERS).for_each(|index| print!("{} ", self.typed.get(index).map_or('_', |&letter| name(letter))));
        } else {
            print!(in Grey, ". . . . . ");
        }
    }

    fn show(&self) {
        clear();
        print!(in White, " WORDLE");
        set_color(Grey);
        if !self.is_over() {
            print!("  guess {}/{ROWS}", self.guesses.len() + 1);
        }
        print!("\n\n");
        for row in 0..ROWS {
            print!("    ");
            self.show_row(row);
            print!("\n");
        }
        print!("\n");
        if self.has_won() {
            print!(in Green, " you got it! ");
        } else if self.is_over() {
            print!(in Red, " the word was ");
            self.answer.iter().for_each(|&letter| print!("{}", name(letter)));
        } else {
            print!(in Grey, " {}", self.message);
        }
        if self.is_over() {
            print!(in Grey, "\n Enter=new game  ESC=quit");
        }
        set_color(Green);
    }
}

fn run() {
    let mut random = Random::from_time(SEED);
    (0..2).for_each(|_| _ = random.number());
    let mut game = Game::new(&mut random);
    game.show();
    loop {
        let Some(key) = poll_key() else {
            sleep_ms(15);
            continue;
        };
        match key {
            ESCAPE => return,
            ENTER | b'\r' if game.is_over() => game = Game::new(&mut random),
            _ if game.is_over() => continue,
            ENTER | b'\r' => game.submit(),
            BACK | DELETE => _ = game.typed.pop(),
            letter if letter.is_ascii_alphabetic() && game.typed.len() < LETTERS => {
                game.typed.push(letter.to_ascii_lowercase());
            }
            _ => continue,
        }
        game.show();
    }
}

ulib::main!(run);
