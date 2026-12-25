#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::cards::{Card, KING, Pile, Run, play_fanfare, show_piles, shuffled};
use ulib::keys::{ESCAPE, wait_for_key};
use ulib::{Random, clear, print, uptime_ms};

const COLUMNS: usize = 10;
const CARDS: usize = 104;
const SEQUENCE: usize = 13;
const SEQUENCES: usize = CARDS / SEQUENCE;
const MOST_ROWS: usize = 11;
const CANCELLED: &str = "Selection cancelled.";

struct Game {
    columns: [Pile; COLUMNS],
    stock: Vec<Card>,
    done: usize,
    selected: Option<Run>,
    message: &'static str,
}

fn continues(card: Card, above: Card) -> bool {
    card.rank + 1 == above.rank
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let mut cards = shuffled(CARDS, random, |index| Card { rank: index % SEQUENCE, suit: 0 }).into_iter();
        let columns = core::array::from_fn(|column| {
            let count = if column < 4 { 6 } else { 5 };
            Pile { cards: cards.by_ref().take(count).collect(), hidden: count - 1 }
        });
        let message = "Pick a column (1-9,0), space=deal.";
        Self { columns, stock: cards.collect(), done: 0, selected: None, message }
    }

    fn has_won(&self) -> bool {
        self.done == SEQUENCES
    }

    fn take_sequence(&mut self, column: usize) -> bool {
        let pile = &mut self.columns[column];
        let Some(start) = pile.cards.len().checked_sub(SEQUENCE) else { return false };
        let is_whole = pile.cards[start].rank == KING && pile.run_start(continues) <= start;
        if is_whole {
            pile.cards.truncate(start);
            pile.turn_top();
            self.done += 1;
        }
        is_whole
    }

    fn pick(&mut self, column: usize) {
        let pile = &self.columns[column];
        let is_empty = pile.cards.is_empty();
        self.selected = (!is_empty).then(|| Run { pile: column, start: pile.run_start(continues) });
        self.message = if is_empty { "That column is empty." } else { "Column picked. Destination: 1-9,0 (c=cancel)." };
    }

    fn move_run(&mut self, run: Run, column: usize) {
        if run.pile == column {
            self.message = "Pick a different destination.";
            return;
        }
        let card = self.columns[run.pile].cards[run.start];
        if self.columns[column].top().is_some_and(|top| !continues(card, top)) {
            self.message = "Illegal move.";
            return;
        }
        let cards = self.columns[run.pile].cards.split_off(run.start);
        self.columns[run.pile].turn_top();
        self.columns[column].cards.extend(cards);
        let is_done = self.take_sequence(column) || self.take_sequence(run.pile);
        self.message = if is_done { "Sequence completed!" } else { "Moved." };
        self.selected = None;
        self.check_win();
    }

    fn deal(&mut self) {
        self.selected = None;
        if self.stock.len() < COLUMNS {
            self.message = "The stock is empty.";
            return;
        }
        if self.columns.iter().any(|pile| pile.cards.is_empty()) {
            self.message = "Fill every empty column before dealing.";
            return;
        }
        for pile in &mut self.columns {
            pile.cards.extend(self.stock.pop());
        }
        let done = (0..COLUMNS).filter(|&column| self.take_sequence(column)).count();
        self.message = if done > 0 { "Dealt a row — sequence completed!" } else { "Dealt a card to every column." };
        self.check_win();
    }

    fn check_win(&mut self) {
        if self.has_won() {
            self.message = "All 8 sequences home — you win!  (n = new game)";
            play_fanfare();
        }
    }

    fn act_on(&mut self, key: u8) -> bool {
        match key {
            b'c' | b'C' => (self.selected, self.message) = (None, CANCELLED),
            b' ' | b'd' | b'D' => self.deal(),
            b'0'..=b'9' => {
                let column = usize::from(key - b'0' + 9) % 10;
                match self.selected {
                    Some(run) => self.move_run(run, column),
                    None => self.pick(column),
                }
            }
            _ => return false,
        }
        true
    }

    fn show(&self) {
        clear();
        print!(in Cyan, " Spider Solitaire");
        if self.has_won() {
            print!(in Teal, "   YOU WIN!");
        }
        print!(in Green, "\n Stock:");
        print!(in Orange, "{}", self.stock.len());
        print!(in Green, " ({} deals)  Done:", self.stock.len() / COLUMNS);
        print!(in Teal, "{}/8", self.done);
        print!(in Green, "\n");
        show_piles(&self.columns, self.selected, MOST_ROWS, " ");
        print!(" ");
        print!(in Orange, "{}", self.message);
        print!(in Green, "\n 1-9,0 column  space deal  c cancel\n n new  q quit\n");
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
