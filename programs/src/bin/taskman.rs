#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use programs::faceplate::{AMBER, DARK_AMBER, DIM, Faceplate, LABEL};
use programs::load::{self, Processor, numbers};
use ulib::keys::{DOWN, ENTER, ESCAPE, UP};
use ulib::{Canvas, canvas, poll_key, process, sleep_ms, uptime_ms};

const SIZE: [i32; 2] = [380, 330];
const LINE: i32 = 18;
const FIRST_LINE: i32 = 42;

struct Task {
    id: Option<u32>,
    line: Vec<u8>,
    use_now: Option<Use>,
    percent: i64,
}

#[derive(Clone, Copy)]
struct Use {
    ticks: i64,
    pages: i64,
}

fn read_use(id: u32) -> Option<Use> {
    let text = load::read(&format!("/proc/{id}/stat"));
    let name_end = text.iter().rposition(|&byte| byte == b')')?;
    let numbers: Vec<i64> = numbers(&text[name_end..]).collect();
    Some(Use { ticks: numbers.get(10)? + numbers.get(11)?, pages: *numbers.get(20)? })
}

fn read_tasks(before: &[Task], passed_ms: i64) -> Vec<Task> {
    const LONGEST_LINE: usize = 79;
    const MOST_SHOWN: usize = ((SIZE[1] - 22 - FIRST_LINE) / LINE) as usize + 1;
    let mut room = [0; 1199];
    let lines = process::list(&mut room).split(|&byte| byte == b'\n').filter(|line| !line.is_empty());
    let read = |line: &[u8]| {
        let start = line.iter().position(|&byte| byte == b'[');
        let id = start.filter(|&start| line.get(start + 1).is_some_and(u8::is_ascii_digit));
        let id = id.and_then(|start| numbers(&line[start..]).next()).map(|id| id as u32);
        let use_now = id.and_then(read_use);
        let earlier = before.iter().find(|task| task.id == id).and_then(|task| task.use_now);
        let ticks = use_now.zip(earlier).map_or(0, |(now, earlier)| now.ticks - earlier.ticks);
        let percent = (ticks * 1000 / passed_ms).clamp(0, 100);
        Task { id, line: line[..line.len().min(LONGEST_LINE)].into(), use_now, percent }
    };
    lines.take(MOST_SHOWN).map(read).collect()
}

fn size_text(pages: i64) -> String {
    let kib = pages * 4;
    if kib >= 1024 { format!("{}.{}M", kib / 1024, kib % 1024 * 10 / 1024) } else { format!("{kib}K") }
}

fn draw_task(surface: &mut Surface, task: &Task, y: i32, is_chosen: bool) {
    if is_chosen {
        surface.fill(Rect::new(10, y - 2, SIZE[0] - 20, LINE), 0x18_2840);
        surface.fill(Rect::new(10, y - 2, 2, LINE), AMBER);
    }
    let states = [("run", 0x5C_E070), ("ready", 0x60_C8F0), ("block", 0xE0_B050), ("stop", 0x90_90A0)];
    let is_in = |state: &str| task.line.windows(state.len()).any(|part| part == state.as_bytes());
    let color = states.into_iter().find(|(state, _)| is_in(state)).map_or(LABEL, |(_, color)| color);
    surface.write([12, y], &task.line, color);
    let mut write_right = |right: i32, text: String, color| {
        surface.write([right - text.len() as i32 * 8, y], &text, color);
    };
    if let Some(now) = task.use_now {
        write_right(SIZE[0] - 52, size_text(now.pages), 0x90_A0B0);
    }
    if task.id.is_some() {
        let color = match task.percent {
            50.. => 0xE0_8050,
            15.. => 0xD0_D060,
            _ => 0x60_7080,
        };
        write_right(SIZE[0] - 14, format!("{}%", task.percent), color);
    }
}

fn draw(surface: &mut Surface, tasks: &[Task], chosen: usize, used: i32, now_ms: u64) {
    surface.faceplate(SIZE);
    surface.write([12, 8], "TASK MANAGER", LABEL);
    surface.fill(Rect::new(12, 26, 112, 2), DARK_AMBER);
    surface.lamp([SIZE[0] - 24, 9]);
    surface.write([SIZE[0] - 76, 8], "MEM", DIM);
    surface.write([SIZE[0] - 38, 8], "CPU", DIM);
    surface.screen([6, 32, SIZE[0] - 12, SIZE[1] - 32 - 24]);
    for ((index, task), y) in tasks.iter().enumerate().zip((FIRST_LINE..).step_by(LINE as usize)) {
        draw_task(surface, task, y, index == chosen);
    }
    let up = now_ms / 1000;
    let up = format!("{}m{:02}s", up / 60, up % 60);
    let status = format!("{} tasks    up {up}    CPU {used}%   up/dn k:close", tasks.len());
    surface.write([12, SIZE[1] - 18], status, DIM);
}

fn run() -> Result<(), canvas::Error> {
    const USUAL_PAUSE_MS: i64 = 700;
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    let mut processor = Processor::default();
    let mut tasks: Vec<Task> = Vec::new();
    let mut last_ms = None;
    let mut chosen = 0_usize;
    loop {
        let now_ms = uptime_ms();
        let passed_ms = last_ms.map_or(USUAL_PAUSE_MS, |last: u64| (now_ms - last).max(1) as i64);
        tasks = read_tasks(&tasks, passed_ms);
        last_ms = Some(now_ms);
        let used = processor.update(&load::read("/proc/stat"));
        draw(&mut canvas.surface(), &tasks, chosen, used, now_ms);
        canvas.show();
        match poll_key() {
            Some(b'q' | ESCAPE) => return Ok(()),
            Some(UP | b'w') => chosen = chosen.saturating_sub(1),
            Some(DOWN | b's') => chosen += 1,
            Some(b'k' | ENTER | b'\r') => {
                const FIRST_PROCESS: u32 = 1;
                let id = tasks.get(chosen).and_then(|task| task.id).filter(|&id| id > FIRST_PROCESS);
                id.into_iter().for_each(process::end);
            }
            _ => {}
        }
        chosen = chosen.min(tasks.len().saturating_sub(1));
        sleep_ms(300);
    }
}

ulib::main!(run);
