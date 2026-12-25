#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use programs::board::{Place, at};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{ENTER, wait_for_key};
use ulib::sound::beep;
use ulib::{Random, clear, print, uptime_ms};

const SIZE: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    You,
    Computer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Piece {
    owner: Player,
    is_king: bool,
}

impl Piece {
    fn directions(self) -> impl Iterator<Item = [isize; 2]> {
        let goes = move |[down, _]: &[isize; 2]| self.is_king || (*down < 0) == (self.owner == Player::You);
        [[-1, -1], [-1, 1], [1, -1], [1, 1]].into_iter().filter(goes)
    }

    fn name(self) -> (u8, Color) {
        match (self.owner, self.is_king) {
            (Player::You, false) => (b'o', Red),
            (Player::You, true) => (b'O', Red),
            (Player::Computer, false) => (b'x', Orange),
            (Player::Computer, true) => (b'X', Orange),
        }
    }
}

#[derive(Clone, Copy)]
struct Move {
    from: Place,
    to: Place,
    taken: Option<Place>,
}

struct Board([[Option<Piece>; SIZE]; SIZE]);

impl Board {
    fn new() -> Self {
        let owner = |row| match row {
            0..3 => Some(Player::Computer),
            5.. => Some(Player::You),
            _ => None,
        };
        let piece = |row: usize, column: usize| {
            let owner = owner(row).filter(|_| (row + column) % 2 == 1)?;
            Some(Piece { owner, is_king: false })
        };
        Self(core::array::from_fn(|row| core::array::from_fn(|column| piece(row, column))))
    }

    fn piece(&self, place: Place) -> Option<Piece> {
        self.0[place.row][place.column]
    }

    fn owned(&self, player: Player) -> impl Iterator<Item = Place> {
        Place::all(SIZE, SIZE).filter(move |&place| self.piece(place).is_some_and(|piece| piece.owner == player))
    }

    fn jumps(&self, from: Place) -> impl Iterator<Item = Move> {
        let piece = self.piece(from);
        piece.into_iter().flat_map(Piece::directions).filter_map(move |[down, across]| {
            let to = from.away([2 * down, 2 * across], [SIZE; 2]).filter(|&to| self.piece(to).is_none())?;
            let taken = from.away([down, across], [SIZE; 2])?;
            let is_enemy = self.piece(taken).is_some_and(|other| Some(other.owner) != piece.map(|piece| piece.owner));
            is_enemy.then_some(Move { from, to, taken: Some(taken) })
        })
    }

    fn steps(&self, from: Place) -> impl Iterator<Item = Move> {
        self.piece(from).into_iter().flat_map(Piece::directions).filter_map(move |direction| {
            let to = from.away(direction, [SIZE; 2]).filter(|&to| self.piece(to).is_none())?;
            Some(Move { from, to, taken: None })
        })
    }

    fn must_jump(&self, player: Player) -> bool {
        self.owned(player).any(|place| self.jumps(place).next().is_some())
    }

    fn can_move(&self, player: Player) -> bool {
        self.must_jump(player) || self.owned(player).any(|place| self.steps(place).next().is_some())
    }

    fn legal(&self, from: Place, to: Place) -> Option<Move> {
        let owner = self.piece(from)?.owner;
        let steps = self.steps(from).filter(|_| !self.must_jump(owner));
        self.jumps(from).chain(steps).find(|step| step.to == to)
    }

    fn go(&mut self, Move { from, to, taken }: Move) {
        let last_row = |piece: Piece| if piece.owner == Player::You { 0 } else { SIZE - 1 };
        let piece = self.0[from.row][from.column].take();
        let crowned = |piece: Piece| Piece { is_king: piece.is_king || to.row == last_row(piece), ..piece };
        self.0[to.row][to.column] = piece.map(crowned);
        if let Some(taken) = taken {
            self.0[taken.row][taken.column] = None;
        }
    }
}

struct Game {
    board: Board,
    cursor: Place,
    selected: Option<Place>,
    last: Option<[Place; 2]>,
    is_over: bool,
    message: &'static str,
}

impl Game {
    fn new() -> Self {
        Self { board: Board::new(), cursor: at(5, 0), selected: None, last: None, is_over: false, message: "Your move" }
    }

    fn check_end(&mut self) {
        let end = if !self.board.can_move(Player::Computer) {
            ("You WIN!  (r replay)", (880, 180))
        } else if !self.board.can_move(Player::You) {
            ("CPU wins.  (r replay)", (165, 260))
        } else {
            return;
        };
        let (message, (hertz, ms)) = end;
        (self.is_over, self.message) = (true, message);
        beep(hertz, ms);
    }

    fn move_computer(&mut self, random: &mut Random) {
        let mut jump = self.board.owned(Player::Computer).find_map(|place| self.board.jumps(place).next());
        if let Some(first) = jump {
            while let Some(next) = jump {
                self.board.go(next);
                self.last = Some([first.from, next.to]);
                jump = self.board.jumps(next.to).next();
            }
        } else {
            let steps: Vec<Move> =
                self.board.owned(Player::Computer).flat_map(|place| self.board.steps(place)).collect();
            if !steps.is_empty() {
                let step = steps[random.below(steps.len() as u32) as usize];
                self.board.go(step);
                self.last = Some([step.from, step.to]);
            }
        }
        self.check_end();
        if !self.is_over {
            let must_jump = self.board.must_jump(Player::You);
            self.message = if must_jump { "Your move - you MUST jump" } else { "Your move" };
        }
    }

    fn choose(&mut self, random: &mut Random) {
        let Some(from) = self.selected else {
            let is_yours = self.board.piece(self.cursor).is_some_and(|piece| piece.owner == Player::You);
            let may_move = !self.board.must_jump(Player::You) || self.board.jumps(self.cursor).next().is_some();
            self.selected = (is_yours && may_move).then_some(self.cursor);
            return;
        };
        if from == self.cursor {
            self.selected = None;
            return;
        }
        let Some(step) = self.board.legal(from, self.cursor) else { return };
        self.board.go(step);
        if step.taken.is_some() && self.board.jumps(step.to).next().is_some() {
            (self.selected, self.message) = (Some(step.to), "Keep jumping!");
            return;
        }
        self.selected = None;
        self.check_end();
        if !self.is_over {
            self.move_computer(random);
        }
    }

    fn cell(&self, place: Place) -> [(u8, Color); 3] {
        let is_target = self.selected.is_some_and(|from| self.board.legal(from, place).is_some());
        let (name, color) = match self.board.piece(place) {
            Some(piece) => piece.name(),
            None if is_target => (b'*', Teal),
            None if (place.row + place.column) % 2 == 1 => (b'.', Grey),
            None => (b' ', Grey),
        };
        let is_last = self.last.is_some_and(|last| last.contains(&place)) && !is_target;
        let color = if is_last { Sky } else { color };
        let is_selected = self.selected == Some(place);
        let color = if is_selected {
            Violet
        } else if self.cursor == place {
            Mint
        } else {
            color
        };
        let [left, right] = if self.cursor == place {
            *b"[]"
        } else if is_selected {
            *b"()"
        } else {
            *b"  "
        };
        [(left, color), (name, color), (right, color)]
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "\n  Checkers");
        print!(in Green, "   you ");
        print!(in Red, "{}  cpu ", self.board.owned(Player::You).count());
        print!(in Orange, "{}\n\n", self.board.owned(Player::Computer).count());
        for row in 0..SIZE {
            print!("    ");
            print_cells((0..SIZE).flat_map(|column| self.cell(at(row, column))));
            print!("\n");
        }
        print!(in Green, "\n  {}\n  arrows move  space select/move  r reset  q quit\n", self.message);
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = Game::new();
    game.show();
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'r' | b'R' => game = Game::new(),
            _ if game.is_over => continue,
            b' ' | ENTER | b'\r' => game.choose(&mut random),
            key => {
                if !game.cursor.move_by_key(key, [SIZE; 2]) {
                    continue;
                }
            }
        }
        game.show();
    }
}

ulib::main!(run);
