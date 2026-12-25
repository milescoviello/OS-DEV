#![no_std]
#![no_main]

use programs::board::{Place, at};
use programs::chess::{Board, Move, Side};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::wait_for_key;
use ulib::sound::beep;
use ulib::{clear, print, sleep_ms};

const SIZE: usize = 8;

struct Game {
    board: Board,
    cursor: Place,
    selected: Option<usize>,
    last: Option<Move>,
    is_over: bool,
    message: &'static str,
}

impl Game {
    fn new() -> Self {
        Self {
            board: Board::new(),
            cursor: at(6, 4),
            selected: None,
            last: None,
            is_over: false,
            message: "Your move (White).",
        }
    }

    fn check_state(&mut self, next: Side) {
        self.is_over = self.board.moves(next).is_empty();
        self.message = match (self.is_over, self.board.is_in_check(next), next) {
            (true, true, Side::White) => "Checkmate - you lose.",
            (true, true, Side::Black) => "Checkmate - you win!",
            (true, false, _) => "Stalemate - draw.",
            (false, true, Side::White) => "Check! your move.",
            (false, true, Side::Black) => "Check to Black.",
            (false, false, Side::White) => "Your move (White).",
            (false, false, Side::Black) => "Black to move.",
        };
    }

    fn go(&mut self, next: Move, hertz: u32) {
        (self.board, self.last) = (self.board.after(next), Some(next));
        beep(hertz, 40);
    }

    fn choose(&mut self) {
        let square = self.cursor.row * SIZE + self.cursor.column;
        if self.board.squares[square].is_some_and(|piece| piece.side == Side::White) {
            self.selected = (self.selected != Some(square)).then_some(square);
            return;
        }
        let Some(from) = self.selected else { return };
        let moves = self.board.moves(Side::White);
        let Some(&next) = moves.iter().find(|next| (next.from, next.to) == (from, square)) else {
            beep(160, 80);
            return;
        };
        self.selected = None;
        self.go(next, 660);
        self.check_state(Side::Black);
        self.show();
        if self.is_over {
            return;
        }
        sleep_ms(120);
        if let Some(next) = self.board.best_move(Side::Black) {
            self.go(next, 440);
        }
        self.check_state(Side::White);
    }

    fn cell(&self, place: Place) -> [(u8, Color); 2] {
        let square = place.row * SIZE + place.column;
        let piece = self.board.squares[square];
        let has_left = self.last.is_some_and(|last| last.from == square);
        let has_moved = has_left || self.last.is_some_and(|last| last.to == square);
        let color = match piece {
            _ if self.selected == Some(square) => Teal,
            _ if self.cursor == place => Sky,
            _ if has_moved => Violet,
            None => Grey,
            Some(piece) if piece.side == Side::White => Mint,
            Some(_) => Gold,
        };
        let empty = if has_left { b'*' } else { b'.' };
        [(piece.map_or(empty, |piece| piece.name()), color), (b' ', color)]
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "  Chess");
        print!(in Green, "  you=White  CPU=Black\n");
        for row in 0..SIZE {
            print!(in Grey, "  {} ", SIZE - row);
            print_cells((0..SIZE).flat_map(|column| self.cell(at(row, column))));
            print!("\n");
        }
        print!(in Grey, "    a b c d e f g h\n");
        ulib::set_color(if self.is_over { Red } else { Green });
        print!("  {}\n", self.message);
        print!(in Green, "  arrows move  space pick/move  r q\n");
    }
}

fn run() {
    let mut game = Game::new();
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => game = Game::new(),
            _ if game.is_over => continue,
            b' ' => game.choose(),
            key => _ = game.cursor.move_by_key(key, [SIZE; 2]),
        }
        game.show();
    }
}

ulib::main!(run);
