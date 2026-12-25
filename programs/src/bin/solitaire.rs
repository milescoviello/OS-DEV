#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::cards::{Card, Foundations, KING, Pile, Run, deck, play_fanfare, show_empty, show_hidden, show_piles};
use ulib::Color::*;
use ulib::keys::{ESCAPE, wait_for_key};
use ulib::{Random, clear, print, set_color, uptime_ms};

const COLUMNS: usize = 7;
const MOST_ROWS: usize = 9;
const ILLEGAL: &str = "Illegal move.";
const CANCELLED: &str = "Selection cancelled.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Waste,
    Column(Run),
}

struct Game {
    columns: [Pile; COLUMNS],
    foundations: Foundations,
    stock: Vec<Card>,
    waste: Vec<Card>,
    selected: Option<Source>,
    message: &'static str,
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut cards = deck(random).into_iter();
        let columns = core::array::from_fn(|hidden| Pile { cards: cards.by_ref().take(hidden + 1).collect(), hidden });
        Self {
            columns,
            foundations: Foundations::default(),
            stock: cards.collect(),
            waste: Vec::new(),
            selected: None,
            message: "Pick a column (1-7), w=waste, space=draw.",
        }
    }

    fn has_won(&self) -> bool {
        self.foundations.is_full()
    }

    fn draw(&mut self) {
        self.selected = None;
        self.message = if let Some(card) = self.stock.pop() {
            self.waste.push(card);
            "Drew a card."
        } else if !self.waste.is_empty() {
            self.stock.extend(self.waste.drain(..).rev());
            "Stock recycled from waste."
        } else {
            "Stock and waste are both empty."
        };
    }

    fn pick_waste(&mut self) {
        let is_empty = self.waste.is_empty();
        self.selected = (!is_empty).then_some(Source::Waste);
        self.message = if is_empty { "The waste is empty." } else { "Waste picked. Destination: 1-7 or f." };
    }

    fn pick(&mut self, column: usize) {
        let Pile { cards, hidden } = &self.columns[column];
        let is_empty = cards.is_empty();
        self.selected = (!is_empty).then_some(Source::Column(Run { pile: column, start: *hidden }));
        self.message =
            if is_empty { "That column is empty." } else { "Column picked. Destination: 1-7 or f (c=cancel)." };
    }

    fn take(&mut self, source: Source) -> Vec<Card> {
        match source {
            Source::Waste => self.waste.pop().into_iter().collect(),
            Source::Column(Run { pile, start }) => {
                let cards = self.columns[pile].cards.split_off(start);
                self.columns[pile].turn_top();
                cards
            }
        }
    }

    fn first_card(&self, source: Source) -> Option<Card> {
        match source {
            Source::Waste => self.waste.last().copied(),
            Source::Column(Run { pile, start }) => self.columns[pile].cards.get(start).copied(),
        }
    }

    fn move_to_column(&mut self, source: Source, column: usize) -> Result<(), &'static str> {
        if matches!(source, Source::Column(run) if run.pile == column) {
            return Err("Pick a different destination.");
        }
        let card = self.first_card(source).ok_or(ILLEGAL)?;
        let fits = self.columns[column].top().map_or(card.rank == KING, |top| card.continues(top));
        if !fits {
            return Err(ILLEGAL);
        }
        let cards = self.take(source);
        self.columns[column].cards.extend(cards);
        Ok(())
    }

    fn move_to_foundation(&mut self, source: Source) -> Result<(), &'static str> {
        if matches!(source, Source::Column(run) if run.start + 1 != self.columns[run.pile].cards.len()) {
            return Err("Only the top card goes to a foundation.");
        }
        let card = self.first_card(source).filter(|&card| self.foundations.takes(card)).ok_or(ILLEGAL)?;
        self.foundations.add(card);
        self.take(source);
        Ok(())
    }

    fn move_all(&mut self) {
        let mut has_moved = false;
        loop {
            let tops = (0..COLUMNS).filter_map(|pile| {
                let start = self.columns[pile].cards.len().checked_sub(1)?;
                Some(Source::Column(Run { pile, start }))
            });
            let sources: Vec<Source> = [Source::Waste].into_iter().chain(tops).collect();
            let moved = sources.into_iter().filter(|&source| self.move_to_foundation(source).is_ok()).count();
            if moved == 0 {
                break;
            }
            has_moved = true;
        }
        self.selected = None;
        self.message = if has_moved { "Auto-played to the foundations." } else { "Nothing could be auto-played." };
        self.check_win();
    }

    fn check_win(&mut self) {
        if self.has_won() {
            self.message = "All 52 home — you win!  (n = new game)";
            play_fanfare();
        }
    }

    fn end_move(&mut self, result: Result<(), &'static str>) {
        match result {
            Ok(()) => {
                self.selected = None;
                self.check_win();
            }
            Err(message) => self.message = message,
        }
    }

    fn act_on(&mut self, key: u8) -> bool {
        match (key, self.selected) {
            (b'c' | b'C', _) => (self.selected, self.message) = (None, CANCELLED),
            (b'a' | b'A', _) => self.move_all(),
            (b' ' | b'd' | b'D', _) => self.draw(),
            (b'w' | b'W', _) => self.pick_waste(),
            (b'1'..=b'7', None) => self.pick((key - b'1').into()),
            (b'1'..=b'7', Some(source)) => {
                let result = self.move_to_column(source, (key - b'1').into());
                self.end_move(result);
            }
            (b'f' | b'F', None) => self.message = "Pick a source first (1-7 or w).",
            (b'f' | b'F', Some(source)) => {
                let result = self.move_to_foundation(source);
                self.end_move(result);
            }
            _ => return false,
        }
        true
    }

    fn show(&self) {
        clear();
        print!(in Cyan, " Klondike Solitaire");
        if self.has_won() {
            print!(in Teal, "   YOU WIN!");
        }
        print!(in Green, "\n F:");
        self.foundations.show();
        print!(" St:");
        if self.stock.is_empty() {
            show_empty()
        } else {
            show_hidden()
        }
        print!("Wt:");
        match self.waste.last() {
            Some(card) => card.show(self.selected == Some(Source::Waste)),
            None => show_empty(),
        }
        print!("\n");
        let run = self.selected.and_then(|source| if let Source::Column(run) = source { Some(run) } else { None });
        show_piles(&self.columns, run, MOST_ROWS, "  ");
        print!("\n ");
        print!(in Orange, "{}", self.message);
        print!(in Green, "\n 1-7 col  w waste  space draw  f foundation\n c cancel  a auto  n new  q quit\n");
        set_color(Green);
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = Game::new(&mut random);
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            ESCAPE if game.selected.is_none() => return,
            ESCAPE => (game.selected, game.message) = (None, CANCELLED),
            b'n' | b'N' => game = Game::new(&mut random),
            _ if game.has_won() => continue,
            key => {
                if !game.act_on(key) {
                    continue;
                }
            }
        }
        game.show();
    }
}

ulib::main!(run);
