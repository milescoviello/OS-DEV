#![no_std]
#![no_main]

use ulib::Color::{self, *};
use ulib::console::print_cells;
use ulib::keys::{ESCAPE, poll_key};
use ulib::{Random, clear, print, sleep_ms};

const WIDTH: usize = 43;
const HEIGHT: i32 = 16;
const TRAIL: i32 = 6;
const CHARACTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789@#$%&*+=<>?/";
const START: u32 = 2_166_136_261;

fn above_the_screen(random: &mut Random) -> i32 {
    -(random.below(HEIGHT as u32) as i32)
}

fn run() {
    let mut random = Random::from_time(START);
    let mut drops: [i32; WIDTH] = core::array::from_fn(|_| above_the_screen(&mut random));
    while !matches!(poll_key(), Some(b'q' | ESCAPE)) {
        let mut screen: [[(u8, Color); WIDTH]; HEIGHT as usize] = [[(b' ', Green); WIDTH]; HEIGHT as usize];
        for (x, drop) in drops.iter_mut().enumerate() {
            for behind in (0..TRAIL).filter(|behind| (0..HEIGHT).contains(&(*drop - behind))) {
                let color = [White, Lime, Lime, Green, Green, Green][behind as usize];
                let character = CHARACTERS[random.below(CHARACTERS.len() as u32) as usize];
                screen[(*drop - behind) as usize][x] = (character, color);
            }
            *drop += 1;
            if *drop - TRAIL >= HEIGHT {
                *drop = above_the_screen(&mut random);
            }
        }
        clear();
        for row in screen {
            print_cells(row);
            print!("\n");
        }
        sleep_ms(90);
    }
}

ulib::main!(run);
