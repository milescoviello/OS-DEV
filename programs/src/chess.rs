use alloc::vec::Vec;

pub const SQUARES: usize = 64;
const SIZE: usize = 8;
const KNIGHT: [[isize; 2]; 8] = [[-2, -1], [-2, 1], [-1, -2], [-1, 2], [1, -2], [1, 2], [2, -1], [2, 1]];
const KING: [[isize; 2]; 8] = [[-1, -1], [-1, 0], [-1, 1], [0, -1], [0, 1], [1, -1], [1, 0], [1, 1]];
const LINES: [[isize; 2]; 8] = [[-1, -1], [-1, 1], [1, -1], [1, 1], [-1, 0], [1, 0], [0, -1], [0, 1]];
const DIAGONALS: usize = 4;
const MATE: i32 = 100_000;
const MOST: i32 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    White,
    Black,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pawn,
    Knight,
    Bishop,
    Rook,
    Queen,
    King,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub kind: Kind,
    pub side: Side,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    pub from: usize,
    pub to: usize,
    becomes_queen: bool,
}

#[derive(Clone, Copy)]
pub struct Board {
    pub squares: [Option<Piece>; SQUARES],
    may_castle: [[bool; 2]; 2],
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::White => Self::Black,
            Self::Black => Self::White,
        }
    }

    fn home_row(self) -> usize {
        match self {
            Self::White => SIZE - 1,
            Self::Black => 0,
        }
    }

    fn forward(self) -> isize {
        match self {
            Self::White => -1,
            Self::Black => 1,
        }
    }
}

impl Piece {
    pub fn name(self) -> u8 {
        let name = b"PNBRQK"[self.kind as usize];
        if self.side == Side::White { name } else { name.to_ascii_lowercase() }
    }

    fn value(self, square: usize) -> i32 {
        let place = if self.side == Side::White { square } else { square ^ (SQUARES - SIZE) };
        [100, 320, 330, 500, 900, 20_000][self.kind as usize] + PLACES[self.kind as usize][place]
    }
}

fn step(square: usize, [down, across]: [isize; 2]) -> Option<usize> {
    let row = (square / SIZE).checked_add_signed(down).filter(|&row| row < SIZE)?;
    let column = (square % SIZE).checked_add_signed(across).filter(|&column| column < SIZE)?;
    Some(row * SIZE + column)
}

fn line(square: usize, direction: [isize; 2]) -> impl Iterator<Item = usize> {
    core::iter::successors(step(square, direction), move |&square| step(square, direction))
}

fn directions(kind: Kind) -> &'static [[isize; 2]] {
    match kind {
        Kind::Bishop => &LINES[..DIAGONALS],
        Kind::Rook => &LINES[DIAGONALS..],
        Kind::Queen => &LINES,
        Kind::Knight => &KNIGHT,
        Kind::King => &KING,
        Kind::Pawn => &[],
    }
}

impl Board {
    pub fn new() -> Self {
        const BACK: [Kind; SIZE] =
            [Kind::Rook, Kind::Knight, Kind::Bishop, Kind::Queen, Kind::King, Kind::Bishop, Kind::Knight, Kind::Rook];
        let piece = |square: usize| {
            let (kind, side) = match square / SIZE {
                0 => (BACK[square % SIZE], Side::Black),
                1 => (Kind::Pawn, Side::Black),
                6 => (Kind::Pawn, Side::White),
                7 => (BACK[square % SIZE], Side::White),
                _ => return None,
            };
            Some(Piece { kind, side })
        };
        Self { squares: core::array::from_fn(piece), may_castle: [[true; 2]; 2] }
    }

    fn is(&self, square: Option<usize>, kind: Kind, side: Side) -> bool {
        square.is_some_and(|square| self.squares[square] == Some(Piece { kind, side }))
    }

    fn first_on(&self, square: usize, direction: [isize; 2]) -> Option<Piece> {
        line(square, direction).find_map(|square| self.squares[square])
    }

    fn is_attacked(&self, square: usize, by: Side) -> bool {
        let is_near = |steps: &[[isize; 2]], kind| steps.iter().any(|&way| self.is(step(square, way), kind, by));
        let pawns = [[-by.forward(), -1], [-by.forward(), 1]];
        let is_on_line = LINES.iter().enumerate().any(|(index, &direction)| {
            let straight = if index < DIAGONALS { Kind::Bishop } else { Kind::Rook };
            self.first_on(square, direction)
                .is_some_and(|piece| piece.side == by && (piece.kind == straight || piece.kind == Kind::Queen))
        });
        is_near(&KNIGHT, Kind::Knight) || is_near(&KING, Kind::King) || is_near(&pawns, Kind::Pawn) || is_on_line
    }

    pub fn is_in_check(&self, side: Side) -> bool {
        let king = (0..SQUARES).find(|&square| self.is(Some(square), Kind::King, side));
        king.is_none_or(|king| self.is_attacked(king, side.other()))
    }

    fn pawn_moves(&self, from: usize, side: Side, moves: &mut Vec<Move>) {
        let forward = side.forward();
        let start_row = side.home_row().wrapping_add_signed(forward);
        let becomes_queen = |to: usize| to / SIZE == side.other().home_row();
        let free = |square: Option<usize>| square.filter(|&square| self.squares[square].is_none());
        if let Some(to) = free(step(from, [forward, 0])) {
            moves.push(Move { from, to, becomes_queen: becomes_queen(to) });
            if let Some(to) = free(step(from, [2 * forward, 0])).filter(|_| from / SIZE == start_row) {
                moves.push(Move { from, to, becomes_queen: false });
            }
        }
        for to in [-1, 1].into_iter().filter_map(|across| step(from, [forward, across])) {
            if self.squares[to].is_some_and(|piece| piece.side != side) {
                moves.push(Move { from, to, becomes_queen: becomes_queen(to) });
            }
        }
    }

    fn castling_moves(&self, from: usize, side: Side, moves: &mut Vec<Move>) {
        let row = side.home_row() * SIZE;
        if from != row + 4 {
            return;
        }
        let ways: [(usize, &[usize], [usize; 2], usize); 2] = [(7, &[5, 6], [5, 6], 6), (0, &[1, 2, 3], [3, 2], 2)];
        for ((rook, free, crossed, to), may_castle) in ways.into_iter().zip(self.may_castle[side as usize]) {
            let has_rook = self.squares[row + rook].is_some_and(|piece| piece.kind == Kind::Rook);
            let is_free = free.iter().all(|column| self.squares[row + column].is_none());
            let is_attacked = |column: usize| self.is_attacked(row + column, side.other());
            if may_castle && has_rook && is_free && !is_attacked(4) && !crossed.into_iter().any(is_attacked) {
                moves.push(Move { from, to: row + to, becomes_queen: false });
            }
        }
    }

    fn piece_moves(&self, from: usize, Piece { kind, side }: Piece, moves: &mut Vec<Move>) {
        if kind == Kind::Pawn {
            return self.pawn_moves(from, side, moves);
        }
        let reach = if matches!(kind, Kind::Knight | Kind::King) { 1 } else { SIZE };
        for &direction in directions(kind) {
            for to in line(from, direction).take(reach) {
                let other = self.squares[to];
                if other.is_none_or(|piece| piece.side != side) {
                    moves.push(Move { from, to, becomes_queen: false });
                }
                if other.is_some() {
                    break;
                }
            }
        }
        if kind == Kind::King {
            self.castling_moves(from, side, moves);
        }
    }

    pub fn moves(&self, side: Side) -> Vec<Move> {
        let mut moves = Vec::with_capacity(64);
        for (square, piece) in self.squares.iter().enumerate() {
            if let Some(piece) = piece.filter(|piece| piece.side == side) {
                self.piece_moves(square, piece, &mut moves);
            }
        }
        moves.retain(|&next| !self.after(next).is_in_check(side));
        moves
    }

    pub fn after(&self, Move { from, to, becomes_queen }: Move) -> Self {
        let mut board = *self;
        let Some(piece) = board.squares[from].take() else { return board };
        if piece.kind == Kind::King && from.abs_diff(to) == 2 {
            let row = from / SIZE * SIZE;
            let (rook, beside) = if to > from { (row + 7, row + 5) } else { (row, row + 3) };
            board.squares[beside] = board.squares[rook].take();
        }
        board.squares[to] = Some(if becomes_queen { Piece { kind: Kind::Queen, ..piece } } else { piece });
        for side in [Side::White, Side::Black] {
            let row = side.home_row() * SIZE;
            for (may_castle, rook) in board.may_castle[side as usize].iter_mut().zip([row + 7, row]) {
                *may_castle &= ![from, to].iter().any(|&square| square == rook || square == row + 4);
            }
        }
        board
    }

    fn value(&self) -> i32 {
        let value = |(square, piece): (usize, &Option<Piece>)| {
            let piece = (*piece)?;
            let value = piece.value(square);
            Some(if piece.side == Side::White { value } else { -value })
        };
        self.squares.iter().enumerate().filter_map(value).sum()
    }

    fn search(&self, side: Side, depth: i32, mut least: i32, most: i32) -> i32 {
        let moves = self.moves(side);
        if moves.is_empty() {
            return if self.is_in_check(side) { -(MATE + depth) } else { 0 };
        }
        if depth == 0 {
            return if side == Side::White { self.value() } else { -self.value() };
        }
        let mut best = -MOST;
        for next in moves {
            best = best.max(-self.after(next).search(side.other(), depth - 1, -most, -least));
            least = least.max(best);
            if least >= most {
                break;
            }
        }
        best
    }

    pub fn best_move(&self, side: Side) -> Option<Move> {
        const DEPTH: i32 = 2;
        let mut best = None;
        for next in self.moves(side) {
            let value = -self.after(next).search(side.other(), DEPTH, -MOST, MOST);
            if best.is_none_or(|(most, _)| value > most) {
                best = Some((value, next));
            }
        }
        best.map(|(_, next)| next)
    }
}

impl Default for Board {
    fn default() -> Self {
        Self::new()
    }
}

#[rustfmt::skip]
const PLACES: [[i32; SQUARES]; 6] = [
    [
          0,   0,   0,   0,   0,   0,   0,   0,
         50,  50,  50,  50,  50,  50,  50,  50,
         10,  10,  20,  30,  30,  20,  10,  10,
          5,   5,  10,  25,  25,  10,   5,   5,
          0,   0,   0,  20,  20,   0,   0,   0,
          5,  -5, -10,   0,   0, -10,  -5,   5,
          5,  10,  10, -20, -20,  10,  10,   5,
          0,   0,   0,   0,   0,   0,   0,   0,
    ],
    [
        -50, -40, -30, -30, -30, -30, -40, -50,
        -40, -20,   0,   0,   0,   0, -20, -40,
        -30,   0,  10,  15,  15,  10,   0, -30,
        -30,   5,  15,  20,  20,  15,   5, -30,
        -30,   0,  15,  20,  20,  15,   0, -30,
        -30,   5,  10,  15,  15,  10,   5, -30,
        -40, -20,   0,   5,   5,   0, -20, -40,
        -50, -40, -30, -30, -30, -30, -40, -50,
    ],
    [
        -20, -10, -10, -10, -10, -10, -10, -20,
        -10,   0,   0,   0,   0,   0,   0, -10,
        -10,   0,   5,  10,  10,   5,   0, -10,
        -10,   5,   5,  10,  10,   5,   5, -10,
        -10,   0,  10,  10,  10,  10,   0, -10,
        -10,  10,  10,  10,  10,  10,  10, -10,
        -10,   5,   0,   0,   0,   0,   5, -10,
        -20, -10, -10, -10, -10, -10, -10, -20,
    ],
    [
          0,   0,   0,   0,   0,   0,   0,   0,
          5,  10,  10,  10,  10,  10,  10,   5,
         -5,   0,   0,   0,   0,   0,   0,  -5,
         -5,   0,   0,   0,   0,   0,   0,  -5,
         -5,   0,   0,   0,   0,   0,   0,  -5,
         -5,   0,   0,   0,   0,   0,   0,  -5,
         -5,   0,   0,   0,   0,   0,   0,  -5,
          0,   0,   0,   5,   5,   0,   0,   0,
    ],
    [
        -20, -10, -10,  -5,  -5, -10, -10, -20,
        -10,   0,   0,   0,   0,   0,   0, -10,
        -10,   0,   5,   5,   5,   5,   0, -10,
         -5,   0,   5,   5,   5,   5,   0,  -5,
          0,   0,   5,   5,   5,   5,   0,  -5,
        -10,   5,   5,   5,   5,   5,   0, -10,
        -10,   0,   5,   0,   0,   0,   0, -10,
        -20, -10, -10,  -5,  -5, -10, -10, -20,
    ],
    [
        -30, -40, -40, -50, -50, -40, -40, -30,
        -30, -40, -40, -50, -50, -40, -40, -30,
        -30, -40, -40, -50, -50, -40, -40, -30,
        -30, -40, -40, -50, -50, -40, -40, -30,
        -20, -30, -30, -40, -40, -30, -30, -20,
        -10, -20, -20, -20, -20, -20, -20, -10,
         20,  20,   0,   0,   0,   0,  20,  20,
         20,  30,  10,   0,   0,  10,  30,  20,
    ],
];
