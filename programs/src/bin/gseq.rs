#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, GREEN, LABEL};
use ulib::keys::{Clicks, DOWN, ESCAPE, UP};
use ulib::sound::beep;
use ulib::{Canvas, canvas, files, poll_key, sleep_ms, uptime_ms};

const SIZE: [i32; 2] = [460, 232];
const GRID: [i32; 2] = [56, 44];
const CELL: i32 = 24;
const STEPS: usize = 16;
const FILE: &str = "SEQ.DAT";

struct Note {
    name: &'static str,
    hertz: u32,
    color: u32,
}

const NOTES: [Note; 5] = [
    Note { name: "A", hertz: 880, color: 0xF0_6060 },
    Note { name: "G", hertz: 784, color: 0xF0_B040 },
    Note { name: "E", hertz: 659, color: 0x60_E060 },
    Note { name: "D", hertz: 587, color: 0x40_C0E0 },
    Note { name: "C", hertz: 523, color: 0x90_70F0 },
];

type Melody = [[bool; NOTES.len()]; STEPS];

fn load() -> Melody {
    let mut melody = Melody::default();
    let mut room = [0; 255];
    let text = files::read(FILE, &mut room).unwrap_or_default();
    for (step, line) in melody.iter_mut().zip(text.split(|&byte| byte == b'\n')) {
        step.iter_mut().zip(line).for_each(|(is_on, &byte)| *is_on = byte == b'1');
    }
    melody
}

fn save(melody: &Melody) {
    let line = |step: &[bool; NOTES.len()]| step.map(|is_on| b'0' + u8::from(is_on)).into_iter().chain(*b"\n");
    let text: Vec<u8> = melody.iter().flat_map(line).collect();
    files::write(FILE, &text);
}

fn play(step: &[bool; NOTES.len()]) {
    if let Some(note) = step.iter().position(|&is_on| is_on) {
        beep(NOTES[note].hertz, 55);
    }
}

fn draw(surface: &mut Surface, melody: &Melody, playing: Option<usize>, interval_ms: u64) {
    let grid_height = NOTES.len() as i32 * CELL;
    surface.faceplate(SIZE);
    surface.write([12, 10], "STEP SEQUENCER", LABEL);
    surface.fill(Rect::new(12, 28, 128, 2), DARK_AMBER);
    surface.lamp([SIZE[0] - 24, 11]);
    surface.screen([28, GRID[1] - 8, SIZE[0] - 40, grid_height + 16]);
    for (y, note) in (GRID[1]..).step_by(CELL as usize).zip(&NOTES) {
        surface.write([36, y + 4], note.name, note.color);
    }
    for (index, step) in melody.iter().enumerate() {
        let x = GRID[0] + index as i32 * CELL;
        let background = match index {
            _ if playing == Some(index) => 0x33_405C,
            _ if index.is_multiple_of(4) => 0x20_242E,
            _ => 0x14_1820,
        };
        for ((y, note), is_on) in (GRID[1]..).step_by(CELL as usize).zip(&NOTES).zip(step) {
            surface.fill(Rect::new(x, y, CELL - 1, CELL - 1), background);
            if *is_on {
                surface.fill(Rect::new(x + 3, y + 3, CELL - 7, CELL - 7), note.color);
            }
        }
    }
    let line = GRID[1] + grid_height + 14;
    let (state, color) = if playing.is_some() { ("PLAYING", GREEN) } else { ("STOPPED", DIM) };
    surface.write([56, line], state, color);
    surface.write([156, line], "TEMPO", DIM);
    let tempo = format!("{}", 60_000 / (interval_ms * 4));
    surface.write([212, line], &tempo, AMBER);
    surface.write([212 + tempo.len() as i32 * 8 + 4, line], "BPM", DIM);
    surface.write([12, SIZE[1] - 16], "click cells   space play   w/s tempo   c clear   q quit", DIM);
}

fn cell_at([x, y]: [i32; 2]) -> Option<(usize, usize)> {
    let step = usize::try_from(x - GRID[0]).ok()? / CELL as usize;
    let note = usize::try_from(y - GRID[1]).ok()? / CELL as usize;
    (step < STEPS && note < NOTES.len()).then_some((step, note))
}

fn run() -> Result<(), canvas::Error> {
    const TEMPO_STEP_MS: u64 = 20;
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut clicks = Clicks::default();
    let mut melody = load();
    let mut playing = None;
    let mut interval_ms = 150;
    let mut last_ms = 0;
    let mut is_changed = true;
    loop {
        let now = uptime_ms();
        if let Some(step) = playing.filter(|_| now - last_ms >= interval_ms) {
            let next = (step + 1) % STEPS;
            playing = Some(next);
            last_ms = now;
            play(&melody[next]);
            is_changed = true;
        }
        if is_changed {
            draw(&mut canvas.surface(), &melody, playing, interval_ms);
            canvas.show();
            is_changed = false;
        }
        if let Some((step, note)) = clicks.poll().and_then(cell_at) {
            melody[step][note] ^= true;
            save(&melody);
            is_changed = true;
        }
        let key = poll_key();
        is_changed |= key.is_some();
        match key {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(b' ') if playing.is_some() => playing = None,
            Some(b' ') => {
                playing = Some(0);
                last_ms = now;
                play(&melody[0]);
            }
            Some(b'c' | b'C') => {
                melody = Melody::default();
                save(&melody);
            }
            Some(b'w' | UP) if interval_ms > 60 => interval_ms -= TEMPO_STEP_MS,
            Some(b's' | DOWN) if interval_ms < 400 => interval_ms += TEMPO_STEP_MS,
            _ => {}
        }
        sleep_ms(if playing.is_some() { 18 } else { 60 });
    }
}

ulib::main!(run);
