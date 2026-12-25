#![no_std]
#![no_main]

use programs::trig::{cosine, sine};
use ulib::keys::{ESCAPE, mouse, poll_key};
use ulib::{Canvas, canvas, sleep_ms, uptime_ms};

const WIDTH: i32 = 360;
const HEIGHT: i32 = 300;
const PARTICLES: usize = 320;
const GRAVITY: i32 = 34;
const NIGHT: u32 = 0x05060E;
const ROCKET: u32 = 0xFFF0C0;
const COLORS: [u32; 7] = [0xFF5050, 0x50FF70, 0x60A0FF, 0xFFD040, 0xFF70D0, 0x50E0E0, 0xFFFFFF];

struct Random(u64);

impl Random {
    fn below(&mut self, limit: i32) -> i32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.0 >> 16 & 0x7FFF) as i32 % limit
    }

    fn color(&mut self) -> u32 {
        COLORS[self.below(COLORS.len() as i32) as usize]
    }
}

#[derive(Clone, Copy, Default)]
struct Particle {
    place: [i32; 2],
    speed: [i32; 2],
    life: i32,
    whole_life: i32,
    color: u32,
    is_rocket: bool,
}

fn dimmed(color: u32, part: i32, whole: i32) -> u32 {
    u32::from_be_bytes(color.to_be_bytes().map(|byte| (i32::from(byte) * part / whole) as u8))
}

struct Sky {
    canvas: Canvas,
    particles: [Particle; PARTICLES],
    random: Random,
}

impl Sky {
    fn free(&mut self) -> Option<&mut Particle> {
        self.particles.iter_mut().find(|particle| particle.life <= 0)
    }

    fn burst(&mut self, place: [i32; 2], color: u32) {
        let count = 24 + self.random.below(16);
        for index in 0..count {
            if self.free().is_none() {
                return;
            }
            let degrees = index * 360 / count;
            let speed = 280 + self.random.below(520);
            let life = 34 + self.random.below(28);
            let speed = [speed * sine(degrees) / 1024, -speed * cosine(degrees) / 1024];
            let new = Particle { place, speed, life, whole_life: life, color, is_rocket: false };
            self.free().into_iter().for_each(|free| *free = new);
        }
    }

    fn launch(&mut self) {
        if self.free().is_none() {
            return;
        }
        let x = (60 + self.random.below(WIDTH - 120)) << 8;
        let across = self.random.below(120) - 60;
        let up = 1500 + self.random.below(500);
        let life = 40 + self.random.below(18);
        let (place, speed) = ([x, (HEIGHT - 4) << 8], [across, -up]);
        let new = Particle { place, speed, life, whole_life: life, color: self.random.color(), is_rocket: true };
        self.free().into_iter().for_each(|free| *free = new);
    }

    fn glow(&mut self, [x, y]: [i32; 2], color: u32) {
        let mut surface = self.canvas.surface();
        surface.set_pixel(x, y, color);
        for (x, y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            surface.set_pixel(x, y, dimmed(color, 1, 2));
        }
    }

    fn fade(&mut self) {
        for pixel in self.canvas.pixels_mut() {
            let parts = [(1, 0x7F_7F7F), (2, 0x3F_3F3F), (3, 0x1F_1F1F)];
            *pixel = parts.into_iter().map(|(shift, mask)| *pixel >> shift & mask).sum::<u32>() | NIGHT;
        }
    }

    fn move_particle(&mut self, index: usize) {
        let particle = &mut self.particles[index];
        if particle.life <= 0 {
            return;
        }
        particle.place = [0, 1].map(|axis| particle.place[axis] + particle.speed[axis]);
        particle.speed[1] += GRAVITY;
        particle.life -= 1;
        let Particle { place, speed, life, whole_life, color, is_rocket } = *particle;
        if is_rocket && (speed[1] >= 0 || life <= 0) {
            self.burst(place, color);
            self.particles[index].life = 0;
            return;
        }
        let color = if is_rocket { ROCKET } else { dimmed(color, life, whole_life) };
        self.glow(place.map(|part| part >> 8), color);
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(WIDTH as u16, HEIGHT as u16)?;
    canvas.pixels_mut().fill(NIGHT);
    let random = Random(22_695_477 ^ uptime_ms());
    let mut sky = Sky { canvas, particles: [Particle::default(); PARTICLES], random };
    let mut was_down = false;
    for frame in 0u32.. {
        sky.fade();
        if frame.is_multiple_of(20) || frame.is_multiple_of(7) && sky.random.below(3) == 0 {
            sky.launch();
        }
        (0..PARTICLES).for_each(|index| sky.move_particle(index));
        let mouse = mouse();
        if mouse.is_left_down && !was_down && mouse.x >= 0 {
            let color = sky.random.color();
            sky.burst([mouse.x << 8, mouse.y << 8], color);
        }
        was_down = mouse.is_left_down;
        sky.canvas.show();
        if matches!(poll_key(), Some(b'q' | ESCAPE)) {
            break;
        }
        sleep_ms(45);
    }
    Ok(())
}

ulib::main!(run);
