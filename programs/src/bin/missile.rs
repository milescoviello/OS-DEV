#![no_std]
#![no_main]

use draw::{Rect, Surface};
use ulib::keys::{Mouse, RawKeys, mouse, place};
use ulib::sound::beep;
use ulib::time::sleep_until_frame_ends;
use ulib::{Canvas, Random, canvas, uptime_ms};

const WIDTH: i32 = 320;
const HEIGHT: i32 = 200;
const GROUND: i32 = 186;
const CITIES: [i32; 6] = [28, 64, 100, 220, 256, 292];
const MISSILES: usize = 24;
const BLASTS: usize = 10;
const LARGEST_BLAST: f32 = 18.0;
const WAVE_MS: u64 = 18_000;
const FIRE_MS: u64 = 220;
const FRAME_MS: u64 = 16;

#[derive(Clone, Copy)]
struct Missile {
    start: f32,
    place: [f32; 2],
    speed: [f32; 2],
}

#[derive(Clone, Copy)]
struct Blast {
    place: [f32; 2],
    radius: f32,
    is_growing: bool,
}

struct Game {
    has_city: [bool; CITIES.len()],
    missiles: [Option<Missile>; MISSILES],
    blasts: [Option<Blast>; BLASTS],
    wave: u32,
    shot_down: i32,
    next_missile: u64,
    next_fire: u64,
    next_wave: u64,
}

fn free_place<T>(list: &mut [Option<T>]) -> Option<&mut Option<T>> {
    list.iter_mut().find(|item| item.is_none())
}

/// Newton's method from half the value on. Six rounds are not enough for a long way, which makes those missiles slower.
fn rough_length([x, y]: [f32; 2]) -> f32 {
    let square = x * x + y * y;
    if square <= 1.0 {
        return 1.0;
    }
    (0..6).fold(square * 0.5, |root, _| 0.5 * (root + square / root))
}

impl Game {
    fn new() -> Self {
        Self {
            has_city: [true; CITIES.len()],
            missiles: [None; MISSILES],
            blasts: [None; BLASTS],
            wave: 1,
            shot_down: 0,
            next_missile: 0,
            next_fire: 0,
            next_wave: uptime_ms() + WAVE_MS,
        }
    }

    fn is_over(&self) -> bool {
        !self.has_city.contains(&true)
    }

    fn add_missile(&mut self, random: &mut Random) {
        const TRIES: u32 = 16;
        let Some(free) = free_place(&mut self.missiles) else { return };
        let mut random_x = |limit: i32| random.below(limit as u32) as usize;
        let start = random_x(WIDTH) as f32;
        let city = (0..TRIES).map(|_| random_x(CITIES.len() as i32)).find(|&city| self.has_city[city]);
        let target = city.map_or_else(|| random_x(WIDTH) as f32, |city| (CITIES[city] + 6) as f32);
        let way = [target - start, GROUND as f32];
        let part = 1.0 / rough_length(way);
        let speed = 0.45 + 0.10 * self.wave as f32;
        *free = Some(Missile { start, place: [start, 0.0], speed: way.map(|way| way * part * speed) });
    }

    fn fire(&mut self, place: [f32; 2]) {
        if let Some(free) = free_place(&mut self.blasts) {
            *free = Some(Blast { place, radius: 1.0, is_growing: true });
            beep(1200, 20);
        }
    }

    fn hit_nearest_city(&mut self, x: f32) {
        let mut nearest = None;
        for city in (0..CITIES.len()).filter(|&city| self.has_city[city]) {
            let distance = ((CITIES[city] + 6) as f32 - x).abs();
            if nearest.is_none_or(|(_, least)| distance < least) {
                nearest = Some((city, distance));
            }
        }
        let Some((city, _)) = nearest else { return };
        self.has_city[city] = false;
        beep(90, 220);
        if self.is_over() {
            beep(70, 500);
        }
    }

    fn move_missiles(&mut self) {
        for index in 0..MISSILES {
            let Some(mut missile) = self.missiles[index] else { continue };
            missile.place = [0, 1].map(|axis| missile.place[axis] + missile.speed[axis]);
            self.missiles[index] = Some(missile);
            let is_caught = self.blasts.iter().flatten().any(|blast| {
                let [x, y] = [0, 1].map(|axis| missile.place[axis] - blast.place[axis]);
                x * x + y * y <= blast.radius * blast.radius
            });
            if is_caught {
                self.missiles[index] = None;
                self.shot_down += 1;
                beep(1600, 15);
            } else if missile.place[1] >= GROUND as f32 {
                self.missiles[index] = None;
                self.hit_nearest_city(missile.place[0]);
            }
        }
    }

    fn step(&mut self, now: u64, random: &mut Random) {
        if now >= self.next_missile {
            self.add_missile(random);
            self.next_missile = now + u64::from(1400u32.saturating_sub(self.wave * 60).max(350));
        }
        for item in &mut self.blasts {
            let Some(blast) = item else { continue };
            blast.radius += if blast.is_growing { 1.3 } else { -0.4 };
            if blast.radius >= LARGEST_BLAST {
                blast.is_growing = false;
            }
            if blast.radius <= 0.0 {
                *item = None;
            }
        }
        self.move_missiles();
        if now >= self.next_wave {
            self.wave += 1;
            self.next_wave = now + WAVE_MS;
        }
    }

    fn draw(&self, surface: &mut Surface) {
        surface.fill(Rect::EVERYTHING, if self.is_over() { 0x3A0808 } else { 0x0A0A20 });
        surface.fill(Rect::new(0, GROUND, WIDTH, HEIGHT - GROUND), 0x244018);
        for (x, has_city) in CITIES.into_iter().zip(self.has_city) {
            if has_city {
                surface.fill(Rect::new(x, GROUND - 8, 12, 8), 0x4488DD);
                surface.fill(Rect::new(x + 3, GROUND - 12, 6, 4), 0x66AAFF);
            } else {
                surface.fill(Rect::new(x, GROUND - 3, 12, 3), 0x403030);
            }
        }
        surface.fill(Rect::new(155, GROUND - 10, 10, 10), 0xC0C0C0);
        for missile in self.missiles.iter().flatten() {
            let [x, y] = missile.place.map(|part| part as i32);
            surface.thin_line([missile.start as i32, 0], [x, y], 0x802020);
            surface.set_pixel(x, y, 0xFF5050);
            surface.set_pixel(x + 1, y, 0xFF8080);
        }
        for blast in self.blasts.iter().flatten() {
            let color = if blast.is_growing { 0xFFFFA0 } else { 0xFFA030 };
            surface.disc(blast.place.map(|part| part as i32), blast.radius as i32, color);
        }
        (0..self.wave.min(30) as i32).for_each(|number| surface.set_pixel(4 + number * 3, 4, 0x70FF70));
        (0..self.shot_down.min(96)).for_each(|number| surface.set_pixel(4 + number * 3, 9, 0xFFE060));
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut random = Random::new(uptime_ms() as u32 | 1);
    let mut canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    let keys = RawKeys::take();
    let mut game = Game::new();
    let mut was_down = false;
    loop {
        let start = uptime_ms();
        for event in keys.events().filter(|event| event.is_down) {
            match event.place {
                place::ESCAPE => return Ok(()),
                place::R if game.is_over() => game = Game::new(),
                _ => {}
            }
        }
        let Mouse { x, y, is_left_down, .. } = mouse();
        let is_down = x >= 0 && is_left_down;
        if !game.is_over() && is_down && !was_down && start >= game.next_fire {
            game.fire([x as f32, y as f32]);
            game.next_fire = start + FIRE_MS;
        }
        was_down = is_down;
        if !game.is_over() {
            game.step(start, &mut random);
        }
        let mut surface = canvas.surface();
        game.draw(&mut surface);
        if x >= 0 {
            surface.fill(Rect::new(x - 4, y, 9, 1), 0xFFFFFF);
            surface.fill(Rect::new(x, y - 4, 1, 9), 0xFFFFFF);
        }
        canvas.show();
        sleep_until_frame_ends(start, FRAME_MS);
    }
}

ulib::main!(run);
