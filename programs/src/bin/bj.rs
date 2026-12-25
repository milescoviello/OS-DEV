#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::cards::{Card, RANKS, deck};
use ulib::Color::*;
use ulib::keys::wait_for_key;
use ulib::score::Score;
use ulib::sound::beep;
use ulib::{Random, clear, print};

const SEED: u32 = 0x2545_F491;
const START_CHIPS: u32 = 100;
const BET: u32 = 10;
const BLACKJACK_WIN: u32 = 15;
const GOAL: u32 = 21;
const DEALER_STANDS: u32 = 17;
const MOST_CARDS: usize = 16;

struct Game {
    deck: Vec<Card>,
    dealer: Vec<Card>,
    yours: Vec<Card>,
    chips: Score,
    is_playing: bool,
    message: &'static str,
}

fn total(hand: &[Card]) -> u32 {
    let value = |card: &Card| match card.rank {
        0 => 11,
        9.. => 10,
        rank => rank as u32 + 1,
    };
    let aces = hand.iter().filter(|card| card.rank == 0).count();
    let sum = hand.iter().map(value).sum::<u32>();
    (0..aces).fold(sum, |sum, _| if sum > GOAL { sum - 10 } else { sum })
}

fn show_card(card: Card) {
    ulib::set_color(if card.is_red() { Red } else { Grey });
    print!("{}{}", RANKS[card.rank], char::from(b"shdc"[card.suit]));
    print!(in Green, " ");
}

impl Game {
    fn draw(&mut self) -> Option<Card> {
        self.deck.pop()
    }

    fn deal(&mut self, random: &mut Random) {
        if self.chips.best < BET {
            self.message = "Out of chips! r = reset";
            return;
        }
        self.deck = deck(random);
        self.deck.reverse();
        (self.dealer, self.yours) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            let card = self.draw();
            self.yours.extend(card);
            let card = self.draw();
            self.dealer.extend(card);
        }
        (self.is_playing, self.message) = (true, "h = hit, s = stand");
        if total(&self.yours) == GOAL {
            self.finish();
        }
    }

    fn hit(&mut self) {
        if self.yours.len() == MOST_CARDS {
            return;
        }
        let card = self.draw();
        self.yours.extend(card);
        if total(&self.yours) > GOAL {
            self.finish();
        } else {
            self.message = "h = hit, s = stand";
        }
    }

    fn end(&mut self, message: &'static str, chips: u32, hertz: u32, ms: u32) {
        (self.message, self.chips.best) = (message, chips);
        beep(hertz, ms);
    }

    fn finish(&mut self) {
        self.is_playing = false;
        let chips = self.chips.best;
        let yours = total(&self.yours);
        if yours > GOAL {
            self.end("BUST! you lose.   d = deal", chips - BET, 196, 220);
            return self.chips.save();
        }
        while total(&self.dealer) < DEALER_STANDS && self.dealer.len() < MOST_CARDS {
            let card = self.draw();
            self.dealer.extend(card);
        }
        let dealers = total(&self.dealer);
        let has_blackjack = yours == GOAL && self.yours.len() == 2;
        let wins = dealers > GOAL || yours > dealers;
        if has_blackjack && (wins || self.dealer.len() > 2) {
            self.end("BLACKJACK! you win 3:2.   d = deal", chips + BLACKJACK_WIN, 880, 160);
        } else if wins {
            self.end("You win!   d = deal", chips + BET, 880, 160);
        } else if yours < dealers {
            self.end("Dealer wins.   d = deal", chips - BET, 196, 220);
        } else if dealers == GOAL && self.dealer.len() == 2 && !has_blackjack {
            self.end("Dealer's BLACKJACK - you lose.   d = deal", chips - BET, 196, 220);
        } else {
            self.message = "Push (tie).   d = deal";
        }
        self.chips.save();
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Blackjack");
        print!(in Green, "    chips ");
        print!(in Yellow, "{}", self.chips.best);
        print!(in Green, "\n\n  Dealer: ");
        for (index, &card) in self.dealer.iter().enumerate() {
            if index == 1 && self.is_playing { print!("?? ") } else { show_card(card) }
        }
        if !self.dealer.is_empty() && !self.is_playing {
            print!(" ({})", total(&self.dealer));
        }
        print!("\n  You:    ");
        self.yours.iter().copied().for_each(show_card);
        if !self.yours.is_empty() {
            print!(" ({})", total(&self.yours));
        }
        print!("\n\n  {}\n  d deal   h hit   s stand   r reset   q quit\n", self.message);
    }
}

fn run() {
    let mut random = Random::from_time(SEED);
    let mut game = Game {
        deck: Vec::new(),
        dealer: Vec::new(),
        yours: Vec::new(),
        chips: Score::load_or("BJ.HI", START_CHIPS),
        is_playing: false,
        message: "Press d to deal (bet 10)",
    };
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => {
                game.chips.best = START_CHIPS;
                game.chips.save();
                (game.dealer, game.yours) = (Vec::new(), Vec::new());
                (game.is_playing, game.message) = (false, "Reset. d = deal.");
            }
            b'd' | b'D' if !game.is_playing => game.deal(&mut random),
            b'h' | b'H' if game.is_playing => game.hit(),
            b's' | b'S' if game.is_playing => game.finish(),
            _ => continue,
        }
        game.show();
    }
}

ulib::main!(run);
