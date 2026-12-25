#![no_std]
#![no_main]

use core::cmp::Ordering;
use core::fmt;

use ulib::Color::*;
use ulib::keys::wait_for_key;
use ulib::sound::beep;
use ulib::{clear, print, sleep_ms};

const PITS: usize = 14;
const YOUR_STORE: usize = 6;
const COMPUTERS_STORE: usize = 13;
const YOUR_MOVE: &str = "Your move: pick a pit (1-6).";

#[derive(Clone, Copy)]
struct Board([u32; PITS]);

impl Board {
    fn new() -> Self {
        Self(core::array::from_fn(|pit| if matches!(pit, YOUR_STORE | COMPUTERS_STORE) { 0 } else { 4 }))
    }

    fn sow(&mut self, start: usize) -> usize {
        let (store, other_store) =
            if start < YOUR_STORE { (YOUR_STORE, COMPUTERS_STORE) } else { (COMPUTERS_STORE, YOUR_STORE) };
        let seeds = core::mem::take(&mut self.0[start]);
        let mut last = start;
        for _ in 0..seeds {
            last = (last + 1) % PITS;
            if last == other_store {
                last = (last + 1) % PITS;
            }
            self.0[last] += 1;
        }
        let is_own = last < store && last + YOUR_STORE >= store;
        if is_own && self.0[last] == 1 && self.0[12 - last] > 0 {
            self.0[store] += core::mem::take(&mut self.0[12 - last]) + core::mem::take(&mut self.0[last]);
        }
        last
    }

    fn is_empty(&self, store: usize) -> bool {
        self.0[store - 6..store].iter().all(|&seeds| seeds == 0)
    }

    fn computers_pit(&self) -> Option<usize> {
        let mut best = None;
        for pit in (7..COMPUTERS_STORE).filter(|&pit| self.0[pit] > 0) {
            let mut after = *self;
            let goes_again = after.sow(pit) == COMPUTERS_STORE;
            let value = (after.0[COMPUTERS_STORE] - self.0[COMPUTERS_STORE]) * 2 + if goes_again { 100 } else { 0 };
            if best.is_none_or(|(most, _)| value > most) {
                best = Some((value, pit));
            }
        }
        best.map(|(_, pit)| pit)
    }
}

struct Game {
    board: Board,
    is_over: bool,
    message: &'static str,
}

impl Game {
    fn new() -> Self {
        Self { board: Board::new(), is_over: false, message: YOUR_MOVE }
    }

    fn check_end(&mut self) -> bool {
        if !self.board.is_empty(YOUR_STORE) && !self.board.is_empty(COMPUTERS_STORE) {
            return false;
        }
        for store in [YOUR_STORE, COMPUTERS_STORE] {
            self.board.0[store] += self.board.0[store - 6..store].iter().sum::<u32>();
            self.board.0[store - 6..store].fill(0);
        }
        self.is_over = true;
        self.message = match self.board.0[YOUR_STORE].cmp(&self.board.0[COMPUTERS_STORE]) {
            Ordering::Greater => "Game over - you win!",
            Ordering::Less => "Game over - CPU wins.",
            Ordering::Equal => "Game over - a tie.",
        };
        true
    }

    fn move_computer(&mut self) {
        while let Some(pit) = self.board.computers_pit() {
            let goes_again = self.board.sow(pit) == COMPUTERS_STORE;
            if self.check_end() {
                return;
            }
            if !goes_again {
                self.message = YOUR_MOVE;
                return;
            }
        }
    }

    fn play(&mut self, pit: usize) {
        let goes_again = self.board.sow(pit) == YOUR_STORE;
        beep(660, 40);
        if self.check_end() {
            return;
        }
        if goes_again {
            self.message = "Landed in your store - go again!";
        } else {
            sleep_ms(150);
            self.move_computer();
        }
    }

    fn show(&self) {
        let pits = &self.board.0;
        clear();
        print!(in Cyan, "  Mancala");
        print!(in Green, "   you vs CPU\n\n");
        print!(in Gold, "  CPU ");
        print!(in Green, "{}\n  store CPU ", Row(pits[7..COMPUTERS_STORE].iter().rev()));
        print!(in Gold, " {:2}", pits[COMPUTERS_STORE]);
        print!(in Green, "   you ");
        print!(in Red, " {:2}\n  YOU ", pits[YOUR_STORE]);
        print!(in Green, "{}\n  pit  {}\n\n  ", Row(pits[..YOUR_STORE].iter()), Row([1, 2, 3, 4, 5, 6].iter()));
        ulib::set_color(if self.is_over { Red } else { Green });
        print!("{}", self.message);
        print!(in Green, "\n  1-6 sow   r reset   q quit\n");
    }
}

struct Row<I>(I);

impl<'a, I: Iterator<Item = &'a u32> + Clone> fmt::Display for Row<I> {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        self.0.clone().try_for_each(|seeds| write!(out, " {seeds:2}"))
    }
}

fn run() {
    let mut game = Game::new();
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => game = Game::new(),
            key @ b'1'..=b'6' if !game.is_over => {
                let pit = usize::from(key - b'1');
                if game.board.0[pit] == 0 {
                    beep(160, 80);
                    continue;
                }
                game.play(pit);
            }
            _ => continue,
        }
        game.show();
    }
}

ulib::main!(run);
