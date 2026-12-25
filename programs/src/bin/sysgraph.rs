#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::{BRIGHT_EDGE, DARK_EDGE, Faceplate, SCAN_LINE, SCREEN};
use programs::load::{self, Memory, Processor};
use ulib::keys::ESCAPE;
use ulib::{Canvas, canvas, poll_key, sleep_ms};

const SIZE: [i32; 2] = [320, 240];
const COLUMNS: usize = 308;
const MOST_CORES: usize = 8;
const HEIGHT: i32 = 90;
const MIDDLE: u32 = 0xE8_C040;
const HIGH: u32 = 0xF0_5858;

fn by_load(percent: i32, [low, middle, high]: [u32; 3]) -> u32 {
    match percent {
        80.. => high,
        50.. => middle,
        _ => low,
    }
}

fn after<'a>(text: &'a [u8], tag: &str) -> Option<&'a [u8]> {
    let start = text.windows(tag.len()).position(|part| part == tag.as_bytes())?;
    Some(&text[start + tag.len()..])
}

fn draw_graph(surface: &mut Surface, history: &VecDeque<i32>, top: i32, [crest, dim]: [u32; 2]) {
    let base = top + HEIGHT - 1;
    for quarter in 1..=3 {
        for x in (2..SIZE[0] - 2).step_by(2) {
            surface.set_pixel(x, base - quarter * HEIGHT / 4, 0x25_2533);
        }
    }
    for (x, &percent) in (2..SIZE[0] - 2).rev().zip(history) {
        let height = percent * HEIGHT / 100;
        surface.fill(Rect::new(x, base - height + 1, 1, height), dim);
        surface.fill(Rect::new(x, base - height + 1, 1, height.min(1)), by_load(percent, [crest, MIDDLE, HIGH]));
    }
}

fn draw_cores(surface: &mut Surface, cores: &[i32]) {
    const SIZE_OF_BAR: [i32; 2] = [12, 18];
    let [width, height] = SIZE_OF_BAR;
    for (x, &percent) in (96..SIZE[0] - 28 - width).step_by(16).zip(cores) {
        let filled = percent * height / 100;
        surface.fill(Rect::new(x, 4, width, height), 0x16_211C);
        surface.fill(Rect::new(x, 4 + height - filled, width, filled), by_load(percent, [0x46_E05A, MIDDLE, HIGH]));
        surface.edges([x, 4, width, height], [0x0C_1210, 0x2A_362F]);
    }
}

#[derive(Default)]
struct Graphs {
    processor: Processor,
    cores: [Processor; MOST_CORES],
    processor_history: VecDeque<i32>,
    memory_history: VecDeque<i32>,
}

fn remember(history: &mut VecDeque<i32>, percent: i32) {
    history.push_front(percent);
    history.truncate(COLUMNS);
}

impl Graphs {
    fn update_cores(&mut self, text: &[u8]) -> Vec<i32> {
        let count = after(text, "\nncpu ").and_then(|count| load::numbers(count).next()).unwrap_or(1);
        let count = count.clamp(1, MOST_CORES as i64) as usize;
        let cores = self.cores.iter_mut().take(count).enumerate();
        cores.map(|(index, core)| after(text, &format!("cpu{index} ")).map_or(0, |times| core.update(times))).collect()
    }

    fn draw(&mut self, surface: &mut Surface) {
        let text = load::read("/proc/stat");
        let used = self.processor.update(&text);
        let cores = self.update_cores(&text);
        let memory = Memory::now();
        remember(&mut self.processor_history, used);
        remember(&mut self.memory_history, memory.percent);

        surface.fill(Rect::EVERYTHING, SCREEN);
        for y in (3..SIZE[1]).step_by(3) {
            surface.fill(Rect::new(1, y, SIZE[0] - 2, 1), SCAN_LINE);
        }
        draw_graph(surface, &self.processor_history, 26, [0x46_E05A, 0x16_401E]);
        draw_graph(surface, &self.memory_history, 142, [0x46_C0E0, 0x16_384A]);
        surface.fill(Rect::new(0, 122, SIZE[0], 1), 0x20_2030);
        surface.write([8, 6], format!("CPU {used}%"), by_load(used, [0x80_FF90, 0xF0_D060, 0xF0_8080]));
        draw_cores(surface, &cores);
        let Memory { percent, used_kib, total_kib } = memory;
        let color = by_load(percent, [0x80_E0FF, 0xF0_D060, 0xF0_8080]);
        surface.write([8, 124], format!("RAM {percent}% {}/{}M", used_kib / 1024, total_kib / 1024), color);
        surface.edges([0, 0, SIZE[0], SIZE[1]], [DARK_EDGE, BRIGHT_EDGE]);
        surface.lamp([SIZE[0] - 22, 6]);
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut graphs = Graphs::default();
    loop {
        graphs.draw(&mut canvas.surface());
        canvas.show();
        if matches!(poll_key(), Some(b'q' | ESCAPE)) {
            return Ok(());
        }
        sleep_ms(500);
    }
}

ulib::main!(run);
