#![no_std]
#![no_main]

use draw::{Rect, Surface};
use ulib::keys::{RawKeys, place};
use ulib::sound::beep;
use ulib::time::sleep_until_frame_ends;
use ulib::{Canvas, canvas, uptime_ms};

const WIDTH: i32 = 320;
const HEIGHT: i32 = 200;
const GROUND: i32 = HEIGHT - 24;
const PAD: [i32; 2] = [132, 188];
const SAFE_SPEED: [f32; 2] = [0.9, 1.3];
const WHOLE_FUEL: f32 = 1000.0;
const FRAME_MS: u64 = 16;

const NIGHT: u32 = 0x05060A;
const STAR: u32 = 0x335577;
const ROCK: u32 = 0x8090A0;
const CAVE: u32 = 0x101418;
const GOOD: u32 = 0x22FF44;
const BAD: u32 = 0xFF3322;
const SAFE: u32 = 0xFFFFFF;
const FAST: u32 = 0xFFCC33;
const FLAME: u32 = 0xFFAA22;

struct Lander {
    place: [f32; 2],
    speed: [f32; 2],
    fuel: f32,
    has_landed: Option<bool>,
}

const START: Lander = Lander { place: [40.0, 24.0], speed: [0.6, 0.0], fuel: WHOLE_FUEL, has_landed: None };

#[derive(Clone, Copy, Default)]
struct Thrust {
    up: bool,
    left: bool,
    right: bool,
}

impl Lander {
    fn step(&mut self, thrust: Thrust) {
        self.speed[1] += 0.018;
        if self.fuel > 0.0 {
            if thrust.up {
                self.speed[1] -= 0.045;
                self.fuel -= 2.0;
            }
            if thrust.left {
                self.speed[0] -= 0.02;
                self.fuel -= 1.0;
            }
            if thrust.right {
                self.speed[0] += 0.02;
                self.fuel -= 1.0;
            }
            self.fuel = self.fuel.max(0.0);
        }
        self.place = [0, 1].map(|axis| self.place[axis] + self.speed[axis]);
        let right = (WIDTH - 1) as f32;
        if !(0.0..=right).contains(&self.place[0]) {
            self.place[0] = self.place[0].clamp(0.0, right);
            self.speed[0] = 0.0;
        }
        if self.place[1] < 0.0 {
            (self.place[1], self.speed[1]) = (0.0, 0.0);
        }
        if self.place[1] >= (GROUND - 6) as f32 {
            self.touch_down();
        }
    }

    fn touch_down(&mut self) {
        self.place[1] = (GROUND - 6) as f32;
        let is_on_pad = self.place[0] > (PAD[0] + 4) as f32 && self.place[0] < (PAD[1] - 4) as f32;
        let is_safe = is_on_pad && self.speed[0].abs() < SAFE_SPEED[0] && self.speed[1].abs() < SAFE_SPEED[1];
        self.has_landed = Some(is_safe);
        let tones: &[(u32, u32)] = if is_safe { &[(880, 100), (1175, 120), (1568, 150)] } else { &[(140, 300)] };
        tones.iter().for_each(|&(hertz, ms)| beep(hertz, ms));
    }

    fn draw(&self, surface: &mut Surface, is_burning: bool) {
        let [x, y] = self.place.map(|part| part as i32);
        let color = match self.has_landed {
            Some(true) => GOOD,
            Some(false) => BAD,
            None if self.speed[1].abs() < SAFE_SPEED[1] => SAFE,
            None => FAST,
        };
        let lines = [[[0, -5], [-4, 4]], [[0, -5], [4, 4]], [[-4, 4], [4, 4]], [[-4, 4], [-6, 7]], [[4, 4], [6, 7]]];
        let at = |[across, down]: [i32; 2]| [x + across, y + down];
        lines.into_iter().for_each(|[from, to]| surface.thin_line_with_late_steps(at(from), at(to), color));
        if self.has_landed.is_none() && is_burning && self.fuel > 0.0 {
            surface.thin_line_with_late_steps([x, y + 5], [x, y + 10], FLAME);
        }
        surface.fill(Rect::new(6, 6, 104, 8), 0x222A33);
        let width = ((self.fuel / WHOLE_FUEL * 100.0) as i32).clamp(0, 100);
        surface.fill(Rect::new(8, 8, width, 4), if self.fuel > 300.0 { 0x33DD55 } else { 0xDD4433 });
    }
}

fn draw_moon(surface: &mut Surface) {
    surface.fill(Rect::EVERYTHING, NIGHT);
    (0..60).for_each(|star| surface.set_pixel((star * 53 + 7) % WIDTH, (star * 31 + 3) % (GROUND - 30), STAR));
    let [left, right] = PAD;
    surface.thin_line_with_late_steps([0, GROUND], [left, GROUND - 8], ROCK);
    surface.thin_line_with_late_steps([left, GROUND - 8], [right, GROUND - 8], GOOD);
    surface.thin_line_with_late_steps([right, GROUND - 8], [WIDTH - 1, GROUND + 4], ROCK);
    surface.fill(Rect::new(0, GROUND + 4, WIDTH, HEIGHT - GROUND - 4), CAVE);
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    let keys = RawKeys::take();
    let mut lander = START;
    let mut held = Thrust::default();
    loop {
        let start = uptime_ms();
        let mut tapped = Thrust::default();
        for event in keys.events() {
            let (held, tapped) = match event.place {
                place::ESCAPE => return Ok(()),
                place::UP | place::W => (&mut held.up, &mut tapped.up),
                place::LEFT | place::A => (&mut held.left, &mut tapped.left),
                place::RIGHT | place::D => (&mut held.right, &mut tapped.right),
                place::R if event.is_down && lander.has_landed.is_some() => {
                    lander = START;
                    continue;
                }
                _ => continue,
            };
            *held = event.is_down;
            *tapped |= event.is_down;
        }
        let thrust =
            Thrust { up: held.up || tapped.up, left: held.left || tapped.left, right: held.right || tapped.right };
        if lander.has_landed.is_none() {
            lander.step(thrust);
        }
        let mut surface = canvas.surface();
        draw_moon(&mut surface);
        lander.draw(&mut surface, thrust.up);
        canvas.show();
        sleep_until_frame_ends(start, FRAME_MS);
    }
}

ulib::main!(run);
