use alloc::vec::Vec;

use ulib::Color::*;
use ulib::console::write;
use ulib::keys::{DOWN, ENTER, RawKeys, UP, place, wait_for_key};
use ulib::{Canvas, clear, files, print, set_color, sleep_ms, uptime_ms};

const MOST_BYTES: usize = 8 << 20;

fn names(ending: &[u8]) -> Vec<Vec<u8>> {
    const LONGEST_LIST: usize = 8192;
    let list = files::list(LONGEST_LIST);
    let names = list.split(|&byte| byte == b'\n').filter_map(|line| line.split(|&byte| byte == b' ').next());
    let is_cartridge =
        |name: &&[u8]| name.len().checked_sub(ending.len()).is_some_and(|at| name[at..].eq_ignore_ascii_case(ending));
    names.filter(is_cartridge).map(Into::into).collect()
}

fn choose(console: &str, names: &[Vec<u8>]) -> Option<usize> {
    let mut chosen = 0;
    while names.len() > 1 {
        clear();
        print!(in Cyan, "\n  {console}");
        print!(in Green, "  - pick a ROM:\n\n");
        for (at, name) in names.iter().enumerate() {
            set_color(if at == chosen { Violet } else { Grey });
            print!("{}", if at == chosen { "   > " } else { "     " });
            write(name);
            print!("\n");
        }
        print!(in Green, "\n  up/down move   Enter play   q quit\n");
        match wait_for_key() {
            b'q' | b'Q' => return None,
            UP => chosen = chosen.saturating_sub(1),
            DOWN => chosen = (chosen + 1).min(names.len() - 1),
            ENTER | b'\r' | b' ' => break,
            _ => {}
        }
    }
    Some(chosen)
}

pub mod button {
    pub const UP: u8 = 0x01;
    pub const DOWN: u8 = 0x02;
    pub const LEFT: u8 = 0x04;
    pub const RIGHT: u8 = 0x08;
    pub const A: u8 = 0x10;
    pub const B: u8 = 0x20;
    pub const START: u8 = 0x40;
    pub const SELECT: u8 = 0x80;
}

fn button_at(key: u8) -> u8 {
    match key {
        place::UP => button::UP,
        place::DOWN => button::DOWN,
        place::LEFT => button::LEFT,
        place::RIGHT => button::RIGHT,
        place::X => button::A,
        place::Z => button::B,
        place::ENTER => button::START,
        place::LEFT_SHIFT | place::RIGHT_SHIFT => button::SELECT,
        _ => 0,
    }
}

struct Pad {
    keys: RawKeys,
    held: u8,
}

impl Pad {
    /// A game looks at its buttons once a frame, so a tap shorter than that still counts for one.
    fn look(&mut self) -> Option<u8> {
        let mut pressed = 0;
        for event in self.keys.events() {
            let button = button_at(event.place);
            match event.is_down {
                _ if event.place == place::ESCAPE => return None,
                true => (self.held, pressed) = (self.held | button, pressed | button),
                false => self.held &= !button,
            }
        }
        Some(self.held | pressed)
    }
}

pub trait Console: Sized {
    const NAME: &str;
    const PROGRAM: &str;
    const ENDING: &[u8];
    const SIZE: [usize; 2];
    const FRAME_US: u64;

    fn open(file: &[u8]) -> Option<Self>;
    fn run_frame(&mut self, buttons: u8);
    fn pixels(&self) -> &[u32];
}

fn load<C: Console>(name: &[u8]) -> Result<C, &'static str> {
    let file = files::read_start(name, MOST_BYTES).filter(|file| !file.is_empty());
    C::open(&file.ok_or("cannot read the ROM from disk")?).ok_or("not a ROM it can play")
}

pub fn play<C: Console>() {
    const MOST_LATE_MS: u64 = 100;
    let names = names(C::ENDING);
    if names.is_empty() {
        return print!("{}: no ROM found on disk\n", C::PROGRAM);
    }
    let Some(chosen) = choose(C::NAME, &names) else { return };
    let mut console: C = match load(&names[chosen]) {
        Ok(console) => console,
        Err(error) => return print!("{}: {error}\n", C::PROGRAM),
    };
    let [width, height] = C::SIZE.map(|side| side as u16);
    let mut canvas = Canvas::new(width, height).expect("a window");
    let mut pad = Pad { keys: RawKeys::take(), held: 0 };
    let (mut start, mut frames) = (uptime_ms(), 0);
    while let Some(buttons) = pad.look() {
        console.run_frame(buttons);
        canvas.pixels_mut().copy_from_slice(console.pixels());
        canvas.show();
        frames += 1;
        let (due, now) = (start + frames * C::FRAME_US / 1000, uptime_ms());
        if now < due {
            sleep_ms((due - now) as u32);
        } else if now > due + MOST_LATE_MS {
            (start, frames) = (now, 0);
        }
    }
}
