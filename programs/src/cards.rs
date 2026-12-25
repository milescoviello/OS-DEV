use alloc::vec::Vec;

use ulib::Color::*;
use ulib::sound::beep;
use ulib::{Random, print, set_color};

pub const RANKS: [&str; 13] = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"];
pub const KING: usize = 12;
const SUITS: &[u8; 4] = b"SHDC";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub rank: usize,
    pub suit: usize,
}

impl Card {
    pub fn is_red(self) -> bool {
        matches!(self.suit, 1 | 2)
    }

    pub fn continues(self, above: Self) -> bool {
        self.rank + 1 == above.rank && self.is_red() != above.is_red()
    }

    pub fn show(self, is_selected: bool) {
        let name = RANKS[self.rank];
        set_color(match (is_selected, self.is_red()) {
            (true, _) => Yellow,
            (false, true) => Red,
            (false, false) => White,
        });
        print!("{name}{}", char::from(SUITS[self.suit]));
        print!(in Green, "{:1$}", "", 3 - name.len());
    }
}

pub fn show_empty() {
    print!(in Grey, "--  ");
    set_color(Green);
}

pub fn show_hidden() {
    print!(in Grey, "## ");
    set_color(Green);
}

/// The first card of the result is the first one to be dealt.
pub fn shuffled(count: usize, random: &mut Random, card: impl Fn(usize) -> Card) -> Vec<Card> {
    let mut deck: Vec<Card> = (0..count).map(card).collect();
    for last in (1..count).rev() {
        deck.swap(last, random.below(last as u32 + 1) as usize);
    }
    deck
}

pub fn deck(random: &mut Random) -> Vec<Card> {
    shuffled(52, random, |index| Card { rank: index % 13, suit: index / 13 })
}

/// Hidden cards lie at the bottom of a pile only.
#[derive(Default)]
pub struct Pile {
    pub cards: Vec<Card>,
    pub hidden: usize,
}

impl Pile {
    pub fn top(&self) -> Option<Card> {
        self.cards.last().copied()
    }

    pub fn turn_top(&mut self) {
        self.hidden = self.hidden.min(self.cards.len().saturating_sub(1));
    }

    pub fn run_start(&self, continues: impl Fn(Card, Card) -> bool) -> usize {
        let open = &self.cards[self.hidden..];
        let breaks = |pair: &[Card]| !continues(pair[1], pair[0]);
        self.hidden + open.windows(2).rposition(breaks).map_or(0, |index| index + 1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub pile: usize,
    pub start: usize,
}

pub fn show_piles(piles: &[Pile], selected: Option<Run>, most_rows: usize, indent: &str) {
    print!("{indent}");
    for pile in 0..piles.len() {
        let is_selected = selected.is_some_and(|run| run.pile == pile);
        set_color(if is_selected { Yellow } else { Green });
        print!("{}{} ", if is_selected { ">" } else { " " }, (pile + 1) % 10);
    }
    print!("\n");
    let deepest = piles.iter().map(|pile| pile.cards.len()).max().unwrap_or(0).max(1);
    for row in 0..deepest.min(most_rows) {
        print!(in Green, "{indent}");
        for (index, pile) in piles.iter().enumerate() {
            let is_selected = selected.is_some_and(|run| run.pile == index && row >= run.start);
            match pile.cards.get(row) {
                Some(_) if row < pile.hidden => show_hidden(),
                Some(card) => card.show(is_selected),
                None if row == 0 => show_empty(),
                None => print!("    "),
            }
        }
        print!("\n");
    }
    if deepest > most_rows {
        print!(in Grey, " (deep columns clipped)\n");
        set_color(Green);
    }
}

#[derive(Clone, Copy, Default)]
pub struct Foundations([usize; 4]);

impl Foundations {
    pub fn takes(&self, card: Card) -> bool {
        self.0[card.suit] == card.rank
    }

    pub fn add(&mut self, card: Card) {
        self.0[card.suit] += 1;
    }

    pub fn is_full(&self) -> bool {
        self.0.iter().sum::<usize>() == 52
    }

    pub fn show(&self) {
        for (suit, count) in self.0.into_iter().enumerate() {
            match count.checked_sub(1) {
                Some(rank) => Card { rank, suit }.show(false),
                None => show_empty(),
            }
        }
    }
}

pub fn play_fanfare() {
    beep(880, 120);
    beep(1175, 120);
    beep(1568, 160);
}
