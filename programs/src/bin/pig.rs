#![no_std]
#![no_main]

use ulib::Color::*;
use ulib::keys::wait_for_key;
use ulib::sound::beep;
use ulib::{Random, clear, print, set_color, sleep_ms, uptime_ms};

const GOAL: u32 = 100;
const COMPUTER_HOLDS: u32 = 20;
const YOUR_TURN: &str = "Your turn - r roll, h hold";

struct Game {
    yours: u32,
    computers: u32,
    turn: u32,
    last_roll: Option<u32>,
    message: &'static str,
}

const START: Game = Game { yours: 0, computers: 0, turn: 0, last_roll: None, message: YOUR_TURN };

fn roll(random: &mut Random) -> u32 {
    1 + random.below(6)
}

impl Game {
    fn is_over(&self) -> bool {
        self.yours >= GOAL || self.computers >= GOAL
    }

    fn move_computer(&mut self, random: &mut Random) {
        (self.turn, self.message) = (0, "CPU's turn...");
        self.show("CPU");
        sleep_ms(500);
        loop {
            let points = roll(random);
            self.last_roll = Some(points);
            self.show("CPU");
            sleep_ms(450);
            if points == 1 {
                self.turn = 0;
                beep(196, 120);
                break;
            }
            self.turn += points;
            let wins = self.computers + self.turn >= GOAL;
            if wins || self.turn >= COMPUTER_HOLDS {
                self.computers += core::mem::take(&mut self.turn);
                if !wins {
                    beep(523, 80);
                }
                break;
            }
        }
        (self.last_roll, self.message) = (None, YOUR_TURN);
    }

    fn roll(&mut self, random: &mut Random) {
        let points = roll(random);
        self.last_roll = Some(points);
        if points > 1 {
            self.turn += points;
            self.message = "Roll again, or hold";
            return;
        }
        self.turn = 0;
        beep(196, 120);
        self.message = "Rolled a 1 - turn lost!";
        self.show("you");
        sleep_ms(600);
        self.move_computer(random);
    }

    fn hold(&mut self, random: &mut Random) {
        self.yours += core::mem::take(&mut self.turn);
        if self.is_over() {
            beep(1046, 220);
        } else {
            beep(659, 80);
            self.move_computer(random);
        }
    }

    fn show(&self, player: &str) {
        clear();
        print!(in Cyan, "\n  Pig");
        print!(in Grey, "   (first to 100)\n\n");
        print!(in Green, "    You: ");
        print!(in Red, "{}", self.yours);
        print!(in Green, "      CPU: ");
        print!(in Yellow, "{}", self.computers);
        print!(in Green, "\n\n    turn ({player}): ");
        print!(in Sky, "{}", self.turn);
        print!(in Green, "    last roll: ");
        match self.last_roll {
            Some(points) => {
                set_color(if points == 1 { Red } else { Teal });
                print!("{points}");
            }
            None => print!("-"),
        }
        print!("\n\n  ");
        if self.yours >= GOAL {
            print!(in Teal, "YOU WIN!  (n = new game)");
        } else if self.computers >= GOAL {
            print!(in Red, "CPU wins.  (n = new game)");
        } else {
            print!(in Green, "{}", self.message);
        }
        print!(in Green, "\n  r roll   h hold   q quit\n");
    }
}

fn run() {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut game = START;
    game.show("you");
    loop {
        match wait_for_key() {
            b'q' | b'Q' => return,
            b'n' | b'N' if game.is_over() => game = START,
            _ if game.is_over() => continue,
            b'r' | b'R' => game.roll(&mut random),
            b'h' | b'H' => game.hold(&mut random),
            _ => continue,
        }
        game.show("you");
    }
}

ulib::main!(run);
