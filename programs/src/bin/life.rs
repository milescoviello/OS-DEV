#![no_std]
#![no_main]

use ulib::Color::*;
use ulib::console::print_cells;
use ulib::keys::{ESCAPE, pressed};
use ulib::{Random, clear, print, sleep_ms};

const WIDTH: usize = 40;
const HEIGHT: usize = 14;

type Cells = [[bool; WIDTH]; HEIGHT];

struct World {
    cells: Cells,
    generation: u32,
    is_paused: bool,
}

fn random_cells(random: &mut Random) -> Cells {
    core::array::from_fn(|_| core::array::from_fn(|_| random.below(4) == 0))
}

impl World {
    fn step(&mut self) {
        let is_alive = |x: usize, y: usize| self.cells[y % HEIGHT][x % WIDTH];
        let next = |x: usize, y: usize| {
            let around =
                (0..9).filter(|&place| place != 4 && is_alive(x + WIDTH + place % 3 - 1, y + HEIGHT + place / 3 - 1));
            matches!((around.count(), is_alive(x, y)), (3, _) | (2, true))
        };
        self.cells = core::array::from_fn(|y| core::array::from_fn(|x| next(x, y)));
        self.generation += 1;
    }

    fn show(&self) {
        clear();
        let state = if self.is_paused { "paused" } else { "run" };
        print!(in Grey, "  life  gen {}  [{state}]\n", self.generation);
        for row in &self.cells {
            print_cells(row.iter().map(|&is_alive| (if is_alive { b'#' } else { b' ' }, Lime)));
            print!("\n");
        }
        print!(in Grey, "space=pause r=rand c=clear s=step q=quit\n");
        ulib::set_color(Green);
    }
}

fn run() {
    let mut random = Random::new(88_172_645);
    let mut world = World { cells: random_cells(&mut random), generation: 0, is_paused: false };
    world.show();
    loop {
        for key in pressed() {
            match key {
                b'q' | ESCAPE => return,
                b' ' => world.is_paused = !world.is_paused,
                b'r' => (world.cells, world.generation) = (random_cells(&mut random), 0),
                b'c' => world = World { cells: [[false; WIDTH]; HEIGHT], generation: 0, is_paused: true },
                b's' if world.is_paused => world.step(),
                _ => {}
            }
            world.show();
        }
        if world.is_paused {
            sleep_ms(40);
        } else {
            world.step();
            world.show();
            sleep_ms(150);
        }
    }
}

ulib::main!(run);
