#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::cards::{Card, Foundations, Pile, Run, deck, play_fanfare, show_empty, show_piles};
use ulib::Color::*;
use ulib::keys::{ESCAPE, wait_for_key};
use ulib::{Random, clear, print, uptime_ms};

const COLUMNS: usize = 8;
const CELL_KEYS: &[u8; 4] = b"qwer";
const MOST_ROWS: usize = 9;
const ILLEGAL: &str = "Illegal move.";
const CANCELLED: &str = "Selection cancelled.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Cell(usize),
    Column(Run),
}

struct Game {
    columns: [Pile; COLUMNS],
    cells: [Option<Card>; CELL_KEYS.len()],
    foundations: Foundations,
    selected: Option<Source>,
    message: &'static str,
}

impl Game {
    fn new(random: &mut Random) -> Self {
        let cards = deck(random);
        let columns = core::array::from_fn(|column| Pile {
            cards: cards.iter().skip(column).step_by(COLUMNS).copied().collect(),
            hidden: 0,
        });
        Self {
            columns,
            cells: [None; CELL_KEYS.len()],
            foundations: Foundations::default(),
            selected: None,
            message: "Pick a cascade (1-8) or a free cell (q w e r).",
        }
    }

    fn has_won(&self) -> bool {
        self.foundations.is_full()
    }

    fn pick(&mut self, column: usize) {
        let pile = &self.columns[column];
        let is_empty = pile.cards.is_empty();
        let start = pile.run_start(Card::continues);
        self.selected = (!is_empty).then_some(Source::Column(Run { pile: column, start }));
        self.message =
            if is_empty { "That column is empty." } else { "Cascade picked. Destination: 1-8, qwer, or f (c=cancel)." };
    }

    fn pick_cell(&mut self, cell: usize) {
        let is_full = self.cells[cell].is_some();
        self.selected = is_full.then_some(Source::Cell(cell));
        self.message =
            if is_full { "Free cell picked. Destination: 1-8, qwer, or f." } else { "That free cell is empty." };
    }

    fn cards(&self, source: Source) -> &[Card] {
        match source {
            Source::Cell(cell) => self.cells[cell].as_slice(),
            Source::Column(Run { pile, start }) => &self.columns[pile].cards[start..],
        }
    }

    fn take(&mut self, source: Source) -> Vec<Card> {
        match source {
            Source::Cell(cell) => self.cells[cell].take().into_iter().collect(),
            Source::Column(Run { pile, start }) => self.columns[pile].cards.split_off(start),
        }
    }

    /// A run moves card by card through the free cells, and each empty column doubles what fits.
    fn longest_move(&self, target: usize) -> usize {
        let cells = self.cells.iter().filter(|cell| cell.is_none()).count();
        let is_free = |&(index, pile): &(usize, &Pile)| index != target && pile.cards.is_empty();
        let columns = self.columns.iter().enumerate().filter(is_free).count();
        (1 + cells) << columns
    }

    fn move_to_column(&mut self, source: Source, column: usize) -> Result<(), &'static str> {
        if matches!(source, Source::Column(run) if run.pile == column) {
            return Err("Pick a different destination.");
        }
        let cards = self.cards(source);
        let fits = self.columns[column].top().is_none_or(|top| cards.first().is_some_and(|card| card.continues(top)));
        if !fits {
            return Err(ILLEGAL);
        }
        if cards.len() > 1 && cards.len() > self.longest_move(column) {
            return Err("Not enough free cells/columns for that run.");
        }
        let cards = self.take(source);
        self.columns[column].cards.extend(cards);
        Ok(())
    }

    fn move_to_cell(&mut self, source: Source, cell: usize) -> Result<(), &'static str> {
        if self.cells[cell].is_some() {
            return Err("That free cell is occupied.");
        }
        let &[card] = self.cards(source) else { return Err("Only one card can go to a free cell.") };
        self.take(source);
        self.cells[cell] = Some(card);
        Ok(())
    }

    fn move_to_foundation(&mut self, source: Source) -> Result<(), &'static str> {
        let &[card] = self.cards(source) else { return Err("Only the top card goes to a foundation.") };
        if !self.foundations.takes(card) {
            return Err(ILLEGAL);
        }
        self.foundations.add(card);
        self.take(source);
        Ok(())
    }

    fn move_all(&mut self) {
        let mut has_moved = false;
        loop {
            let cells = (0..self.cells.len()).map(Source::Cell);
            let tops = (0..COLUMNS).filter_map(|pile| {
                let start = self.columns[pile].cards.len().checked_sub(1)?;
                Some(Source::Column(Run { pile, start }))
            });
            let sources: Vec<Source> = cells.chain(tops).collect();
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
        let cell = CELL_KEYS.iter().position(|&name| name == key);
        match (key, cell, self.selected) {
            (b'c' | b'C', ..) => (self.selected, self.message) = (None, CANCELLED),
            (b'a' | b'A', ..) => self.move_all(),
            (b'1'..=b'8', _, None) => self.pick((key - b'1').into()),
            (b'1'..=b'8', _, Some(source)) => {
                let result = self.move_to_column(source, (key - b'1').into());
                self.end_move(result);
            }
            (_, Some(cell), None) => self.pick_cell(cell),
            (_, Some(cell), Some(source)) => {
                let result = self.move_to_cell(source, cell);
                self.end_move(result);
            }
            (b'f' | b'F', _, None) => self.message = "Pick a source first (1-8 or q w e r).",
            (b'f' | b'F', _, Some(source)) => {
                let result = self.move_to_foundation(source);
                self.end_move(result);
            }
            _ => return false,
        }
        true
    }

    fn show(&self) {
        clear();
        print!(in Cyan, " FreeCell");
        if self.has_won() {
            print!(in Teal, "   YOU WIN!");
        }
        print!(in Green, "\n Free:");
        for (index, cell) in self.cells.iter().enumerate() {
            match cell {
                Some(card) => card.show(self.selected == Some(Source::Cell(index))),
                None => show_empty(),
            }
        }
        print!(" Fnd:");
        self.foundations.show();
        print!("\n");
        print!(in Grey, "       q   w   e   r        S   H   D   C\n");
        ulib::set_color(Green);
        let run = self.selected.and_then(|source| if let Source::Column(run) = source { Some(run) } else { None });
        show_piles(&self.columns, run, MOST_ROWS, " ");
        print!(" ");
        print!(in Orange, "{}", self.message);
        print!(in Green, "\n 1-8 cascade  qwer cell  f found  a auto\n c cancel  n new  Q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = Game::new(&mut random);
    game.show();
    loop {
        match wait_for_key() {
            b'Q' => return,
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
