#![no_std]
#![no_main]

use core::cmp::Ordering;

use programs::board::{Place, at};
use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::wait_for_key;
use ulib::sound::beep;
use ulib::{clear, print, sleep_ms};

const SIZE: usize = 9;
const SIDES: [[isize; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];
const YOUR_MOVE: &str = "Your move: draw an edge.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    You,
    Computer,
}

/// Dots lie where both numbers are even and boxes where both are odd. An edge lies between two dots.
struct Game {
    grid: [[Option<Player>; SIZE]; SIZE],
    cursor: Place,
    is_over: bool,
    message: &'static str,
}

fn is_edge(place: Place) -> bool {
    place.row % 2 != place.column % 2
}

fn is_box(place: Place) -> bool {
    place.row % 2 == 1 && place.column % 2 == 1
}

impl Game {
    fn new() -> Self {
        Self { grid: [[None; SIZE]; SIZE], cursor: at(0, 1), is_over: false, message: YOUR_MOVE }
    }

    fn is_drawn(&self, place: Place) -> bool {
        self.grid[place.row][place.column].is_some()
    }

    fn boxes_at(edge: Place) -> impl Iterator<Item = Place> {
        SIDES.into_iter().filter_map(move |side| edge.away(side, [SIZE; 2])).filter(|&place| is_box(place))
    }

    fn drawn_sides(&self, place: Place) -> usize {
        SIDES.into_iter().filter_map(|side| place.away(side, [SIZE; 2])).filter(|&edge| self.is_drawn(edge)).count()
    }

    fn free_edges(&self) -> impl Iterator<Item = Place> {
        Place::all(SIZE, SIZE).filter(|&place| is_edge(place) && !self.is_drawn(place))
    }

    fn draw(&mut self, edge: Place, player: Player) -> bool {
        self.grid[edge.row][edge.column] = Some(player);
        let mut has_box = false;
        for place in Self::boxes_at(edge) {
            if self.drawn_sides(place) == SIDES.len() {
                self.grid[place.row][place.column] = Some(player);
                has_box = true;
            }
        }
        beep(if player == Player::You { 660 } else { 330 }, 40);
        has_box
    }

    fn count(&self, player: Player) -> usize {
        Place::all(SIZE, SIZE)
            .filter(|&place| is_box(place) && self.grid[place.row][place.column] == Some(player))
            .count()
    }

    fn check_end(&mut self) -> bool {
        let is_over = self.free_edges().next().is_none();
        self.is_over = is_over;
        if is_over {
            self.message = match self.count(Player::You).cmp(&self.count(Player::Computer)) {
                Ordering::Greater => "All drawn - you win!",
                Ordering::Less => "All drawn - CPU wins.",
                Ordering::Equal => "All drawn - a tie.",
            };
        }
        is_over
    }

    fn move_computer(&mut self) {
        loop {
            let has_box_with = |sides: usize| {
                move |game: &Self, edge: Place| Self::boxes_at(edge).any(|place| game.drawn_sides(place) == sides)
            };
            let (completes, prepares) = (has_box_with(3), has_box_with(2));
            let edge = self.free_edges().find(|&edge| completes(self, edge));
            let edge = edge.or_else(|| self.free_edges().find(|&edge| !prepares(self, edge)));
            let Some(edge) = edge.or_else(|| self.free_edges().next()) else { return };
            let has_box = self.draw(edge, Player::Computer);
            if self.check_end() {
                return;
            }
            if !has_box {
                self.message = YOUR_MOVE;
                return;
            }
        }
    }

    fn play(&mut self) {
        if !is_edge(self.cursor) || self.is_drawn(self.cursor) {
            beep(160, 80);
            return;
        }
        let has_box = self.draw(self.cursor, Player::You);
        if self.check_end() {
            return;
        }
        if has_box {
            self.message = "You claimed a box - go again!";
        } else {
            sleep_ms(150);
            self.move_computer();
        }
    }

    fn cell(&self, place: Place) -> (u8, Color) {
        let owner = self.grid[place.row][place.column];
        let (name, color) = match owner {
            _ if !is_edge(place) && !is_box(place) => (b'.', Grey),
            None => (b' ', Orange),
            Some(_) if is_edge(place) => (if place.row % 2 == 1 { b'|' } else { b'-' }, Orange),
            Some(Player::You) => (b'Y', Red),
            Some(Player::Computer) => (b'C', Gold),
        };
        match (place == self.cursor, name) {
            (true, b' ') => (b'+', Sky),
            (true, name) => (name, Sky),
            (false, name) => (name, color),
        }
    }

    fn show(&self) {
        clear();
        print!(in Cyan, "  Dots and Boxes");
        print!(in Green, "   you ");
        print!(in Red, "{}", self.count(Player::You));
        print!(in Green, "  cpu ");
        print!(in Gold, "{}", self.count(Player::Computer));
        print!(in Green, "\n\n");
        for row in 0..SIZE {
            print!("   ");
            print_cells((0..SIZE).flat_map(|column| [self.cell(at(row, column)), (b' ', Green)]));
            print!("\n");
        }
        print!("\n  ");
        ulib::set_color(if self.is_over { Red } else { Green });
        print!("{}", self.message);
        print!(in Green, "\n  arrows move  space draw  r q\n");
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
            b' ' => game.play(),
            key => _ = game.cursor.move_by_key(key, [SIZE; 2]),
        }
        game.show();
    }
}

ulib::main!(run);
