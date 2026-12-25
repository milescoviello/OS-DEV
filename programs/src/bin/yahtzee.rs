#![no_std]
#![no_main]

use ulib::Color::*;
use ulib::keys::{DOWN, ENTER, UP, wait_for_key};
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, set_color, uptime_ms};

const NAMES: [&str; 13] = [
    "Ones",
    "Twos",
    "Threes",
    "Fours",
    "Fives",
    "Sixes",
    "3 of a kind",
    "4 of a kind",
    "Full house",
    "Sm straight",
    "Lg straight",
    "YAHTZEE",
    "Chance",
];
const DICE: usize = 5;
const FACES: usize = 6;
const ROLLS: u32 = 3;
const BONUS_FROM: u32 = 63;
const BONUS: u32 = 35;

struct Game {
    dice: [usize; DICE],
    is_held: [bool; DICE],
    rolls: u32,
    scores: [Option<u32>; NAMES.len()],
    cursor: usize,
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut game =
            Self { dice: [1; DICE], is_held: [false; DICE], rolls: 0, scores: [None; NAMES.len()], cursor: 0 };
        game.start_turn(random);
        game
    }

    fn is_over(&self) -> bool {
        self.scores.iter().all(Option::is_some)
    }

    fn start_turn(&mut self, random: &mut Random) {
        (self.is_held, self.rolls) = ([false; DICE], ROLLS);
        self.roll(random);
        self.cursor = self.scores.iter().position(Option::is_none).unwrap_or(0);
    }

    fn roll(&mut self, random: &mut Random) {
        for (die, _) in self.dice.iter_mut().zip(self.is_held).filter(|(_, is_held)| !is_held) {
            *die = 1 + random.below(FACES as u32) as usize;
        }
        self.rolls -= 1;
    }

    fn value(&self, category: usize) -> u32 {
        let count = |face: usize| self.dice.iter().filter(|&&die| die == face).count();
        let most = (1..=FACES).map(count).max().unwrap_or(0);
        let has = |size: usize| (1..=FACES).any(|face| count(face) == size);
        let has_row = |len: usize| (1..=FACES + 1 - len).any(|first| (first..first + len).all(|face| count(face) > 0));
        let sum = self.dice.iter().sum::<usize>() as u32;
        let (is_reached, value) = match category {
            0..FACES => (true, (count(category + 1) * (category + 1)) as u32),
            6 => (most >= 3, sum),
            7 => (most >= 4, sum),
            8 => (has(3) && has(2), 25),
            9 => (has_row(4), 30),
            10 => (has_row(5), 40),
            11 => (most == DICE, 50),
            _ => (true, sum),
        };
        if is_reached { value } else { 0 }
    }

    fn total(&self) -> u32 {
        let sum = |scores: &[Option<u32>]| scores.iter().flatten().sum::<u32>();
        sum(&self.scores) + if sum(&self.scores[..FACES]) >= BONUS_FROM { BONUS } else { 0 }
    }

    fn move_cursor(&mut self, by: usize) {
        loop {
            self.cursor = (self.cursor + by) % NAMES.len();
            if self.scores[self.cursor].is_none() {
                return;
            }
        }
    }

    fn enter_score(&mut self, random: &mut Random, best: &mut Score) {
        self.scores[self.cursor] = Some(self.value(self.cursor));
        beep(660, 40);
        if self.is_over() {
            best.raise_to(self.total());
            beep(1046, 200);
        } else {
            self.start_turn(random);
        }
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "  Yahtzee");
        print!(in Green, "  total ");
        print!(in Red, "{}", self.total());
        print!(in Green, "  hi ");
        print!(in Sky, "{}", best.best);
        print!(in Green, "\n  dice:");
        for (die, is_held) in self.dice.iter().zip(self.is_held) {
            set_color(if is_held { Sky } else { Orange });
            print!(" {die}{}", if is_held { "*" } else { " " });
        }
        print!(in Grey, "  rolls {}\n", self.rolls);
        for (category, name) in NAMES.into_iter().enumerate() {
            let is_selected = category == self.cursor && !self.is_over();
            set_color(match (is_selected, self.scores[category]) {
                (true, _) => Violet,
                (false, Some(_)) => Grey,
                (false, None) => Green,
            });
            print!("{}{name:12}", if is_selected { " > " } else { "   " });
            match self.scores[category] {
                Some(score) => print!(in Grey, "{score}\n"),
                None => print!(in Teal, "({})\n", self.value(category)),
            }
        }
        if self.is_over() {
            set_color(if self.total() >= best.best { Teal } else { Green });
            print!("  Game over - total {}   r new game", self.total());
        } else {
            print!(in Green, "  1-5 hold  r roll  Enter score  q quit");
        }
        print!(in Green, "\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("YAHTZEE.HI");
    let mut game = Game::new(&mut random);
    game.show(&best);
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' if game.is_over() => game = Game::new(&mut random),
            b'r' | b'R' if game.rolls > 0 => game.roll(&mut random),
            b'r' | b'R' => {}
            _ if game.is_over() => continue,
            key @ b'1'..=b'5' => game.is_held[usize::from(key - b'1')] ^= true,
            UP => game.move_cursor(NAMES.len() - 1),
            DOWN => game.move_cursor(1),
            ENTER | b'\r' => game.enter_score(&mut random, &mut best),
            _ => continue,
        }
        game.show(&best);
    }
}

ulib::main!(run);
