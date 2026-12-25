#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::cards::{Card, deck};
use ulib::Color::*;
use ulib::keys::wait_for_key;
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print, uptime_ms};

const HAND: usize = 5;
const START_CREDITS: u32 = 100;
const RANKS: &[u8; 13] = b"23456789TJQKA";
const JACK: usize = 9;
const ACE: usize = 12;

struct Game {
    deck: Vec<Card>,
    hand: [Card; HAND],
    is_held: [bool; HAND],
    credits: u32,
    result: Option<(u32, &'static str)>,
}

fn value(hand: &[Card; HAND]) -> (u32, &'static str) {
    let count = |rank: usize| hand.iter().filter(|card| card.rank == rank).count();
    let has = |ranks: &[usize]| ranks.iter().all(|&rank| count(rank) > 0);
    let groups = |size: usize| (0..RANKS.len()).filter(|&rank| count(rank) == size).count();
    let is_flush = hand.iter().all(|card| card.suit == hand[0].suit);
    let (lowest, highest) = hand.iter().fold((ACE, 0), |(low, high), card| (low.min(card.rank), high.max(card.rank)));
    let is_straight = groups(1) == HAND && (highest - lowest == 4 || has(&[ACE, 0, 1, 2, 3]));
    let has_high_pair = (JACK..=ACE).any(|rank| count(rank) == 2);
    match (is_flush, is_straight) {
        (true, true) if has(&[8, 11, ACE]) => (250, "ROYAL FLUSH!!"),
        (true, true) => (50, "Straight flush"),
        _ if groups(4) > 0 => (25, "Four of a kind"),
        _ if groups(3) > 0 && groups(2) > 0 => (9, "Full house"),
        (true, _) => (6, "Flush"),
        (_, true) => (4, "Straight"),
        _ if groups(3) > 0 => (3, "Three of a kind"),
        _ if groups(2) == 2 => (2, "Two pair"),
        _ if has_high_pair => (1, "Jacks or better"),
        _ => (0, "No win"),
    }
}

impl Game {
    fn new(credits: u32, random: &mut Random) -> Self {
        let mut deck = deck(random);
        let rest = deck.split_off(HAND);
        let hand = core::array::from_fn(|index| deck[index]);
        Self { deck: rest, hand, is_held: [false; HAND], credits: credits - 1, result: None }
    }

    fn draw(&mut self, best: &mut Score) {
        let mut new = self.deck.iter().copied();
        for (card, is_held) in self.hand.iter_mut().zip(self.is_held) {
            *card = if is_held { *card } else { new.next().unwrap_or(*card) };
        }
        let result = value(&self.hand);
        self.credits += result.0;
        self.result = Some(result);
        best.raise_to(self.credits);
        beep(if result.0 > 0 { 880 } else { 220 }, 90);
    }

    fn show(&self, best: &Score) {
        clear();
        print!(in Cyan, "  Video Poker");
        print!(in Green, "    credits ");
        print!(in Red, "{}", self.credits);
        print!(in Green, "  best ");
        print!(in Sky, "{}", best.best);
        print!(in Green, "\n\n    1    2    3    4    5\n  ");
        for card in self.hand {
            ulib::set_color(if card.is_red() { Gold } else { Mint });
            print!("[{}{}] ", char::from(RANKS[card.rank]), char::from(b"SHDC"[card.suit]));
        }
        print!("\n  ");
        for is_held in self.is_held {
            print!(in Teal, "{}", if is_held { "HELD " } else { " --  " });
        }
        print!(in Green, "\n\n  ");
        match self.result {
            Some((pay @ 1.., name)) => print!(in Red, "{name}  +{pay}"),
            Some((_, name)) => print!("{name}"),
            None => print!("Hold cards (1-5), then Space"),
        }
        print!(in Green, "\n\n");
        if self.credits == 0 && self.result.is_some() {
            print!("  Out of credits. Space = free 100\n");
        }
        print!("  1-5 hold   space {}   q quit\n", if self.result.is_some() { "deal" } else { "draw" });
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut best = Score::load("VPOKER.HI");
    best.best = best.best.max(START_CREDITS);
    let mut game = Game::new(START_CREDITS, &mut random);
    game.show(&best);
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            key @ b'1'..=b'5' if game.result.is_none() => game.is_held[usize::from(key - b'1')] ^= true,
            b' ' if game.result.is_none() => game.draw(&mut best),
            b' ' => {
                let credits = if game.credits == 0 { START_CREDITS } else { game.credits };
                game = Game::new(credits, &mut random);
            }
            _ => continue,
        }
        game.show(&best);
    }
}

ulib::main!(run);
