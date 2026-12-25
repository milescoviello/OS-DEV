use ulib::Color::{self, *};
use ulib::Random;

pub const KINDS: [(u8, Color); 6] =
    [(b'R', Red), (b'Y', Yellow), (b'G', Lime), (b'C', Cyan), (b'B', Blue), (b'P', Pink)];

pub type Jewel = Option<usize>;
pub type Board<const COLUMNS: usize, const ROWS: usize> = [[Jewel; COLUMNS]; ROWS];

pub fn random_jewel(random: &mut Random) -> usize {
    random.below(KINDS.len() as u32) as usize
}

/// Three equal jewels in one of the directions, and longer rows as well, because they consist of threes.
pub fn matches<const COLUMNS: usize, const ROWS: usize>(
    board: &Board<COLUMNS, ROWS>,
    directions: &[[isize; 2]],
) -> Option<[[bool; COLUMNS]; ROWS]> {
    let mut marked = [[false; COLUMNS]; ROWS];
    for &[across, down] in directions {
        for (y, x) in (0..ROWS).flat_map(|y| (0..COLUMNS).map(move |x| (y, x))) {
            let place = |step: isize| {
                let (x, y) = (x.checked_add_signed(across * step)?, y.checked_add_signed(down * step)?);
                (x < COLUMNS && y < ROWS).then_some((x, y))
            };
            let [Some(first), Some(second), Some(third)] = [0, 1, 2].map(place) else { continue };
            let [a, b, c] = [first, second, third].map(|(x, y)| board[y][x]);
            if a.is_some() && a == b && b == c {
                [first, second, third].into_iter().for_each(|(x, y)| marked[y][x] = true);
            }
        }
    }
    marked.as_flattened().contains(&true).then_some(marked)
}

pub fn take_out<const COLUMNS: usize, const ROWS: usize>(
    board: &mut Board<COLUMNS, ROWS>,
    marked: &[[bool; COLUMNS]; ROWS],
) -> u32 {
    let cells = board.as_flattened_mut().iter_mut().zip(marked.as_flattened());
    cells.filter(|(_, is_marked)| **is_marked).map(|(cell, _)| *cell = None).count() as u32
}

pub fn fall<const COLUMNS: usize, const ROWS: usize>(board: &mut Board<COLUMNS, ROWS>, mut new: impl FnMut() -> Jewel) {
    for x in 0..COLUMNS {
        let mut filled = ROWS;
        for y in (0..ROWS).rev().filter(|&y| board[y][x].is_some()).collect::<alloc::vec::Vec<_>>() {
            filled -= 1;
            board[filled][x] = board[y][x];
        }
        (0..filled).rev().for_each(|y| board[y][x] = new());
    }
}
