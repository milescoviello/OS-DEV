#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use draw::{Rect, Surface};
use formula::{Angles, graph};
use number::{ceil, floor, to_int, to_text};
use programs::faceplate::Faceplate;
use ulib::keys::{BACK, DELETE, DOWN, ENTER, ESCAPE, LEFT, RIGHT, TAB, UP};
use ulib::{Canvas, canvas, files, poll_key, program, sleep_ms};

const SIZE: [i32; 2] = [512, 360];
const BAR: i32 = 14;
const TOP: i32 = BAR;
const HEIGHT: i32 = SIZE[1] - 2 * BAR;
const MOST_CURVES: usize = 4;
const LONGEST_CURVE: usize = 63;
const LONGEST_TEXT: usize = 127;
const LONGEST_COMMAND: usize = 47;

const BACKGROUND: u32 = 0x0A_0A18;
const GRID: u32 = 0x1E_2340;
const AXIS: u32 = 0x55_6099;
const BAR_COLOR: u32 = 0x14_1830;
const TEXT: u32 = 0xC8_D0F0;
const DIM: u32 = 0x7A_86B0;
const CARET: u32 = 0xFF_4FA3;
const AREA: u32 = 0x12_3A44;
const SLOPE: u32 = 0xB0_A6E6;
const ROOT: u32 = 0xFF_8828;
const CURVES: [u32; MOST_CURVES] = [0x35_E0D0, 0xFF_4FA3, 0xF0_D000, 0x46_E05A];

#[derive(Clone, Copy)]
struct View {
    x: [f64; 2],
    y: [f64; 2],
}

const FIRST_VIEW: View = View { x: [-10.0, 10.0], y: [-6.0, 6.0] };

impl View {
    fn x_at(self, column: i32, columns: i32) -> f64 {
        self.x[0] + (self.x[1] - self.x[0]) * f64::from(column) / f64::from(columns - 1)
    }

    fn column(self, x: f64) -> i32 {
        to_int((x - self.x[0]) / (self.x[1] - self.x[0]) * f64::from(SIZE[0] - 1) + 0.5)
    }

    fn row(self, y: f64) -> i32 {
        TOP + to_int((self.y[1] - y) / (self.y[1] - self.y[0]) * f64::from(HEIGHT - 1) + 0.5)
    }

    fn zoom(&mut self, factor: f64) {
        for range in [&mut self.x, &mut self.y] {
            let middle = (range[0] + range[1]) * 0.5;
            let half = (range[1] - range[0]) * 0.5 / factor;
            *range = [middle - half, middle + half];
        }
    }
}

fn moved(range: [f64; 2], by: f64) -> [f64; 2] {
    let by = (range[1] - range[0]) * by;
    range.map(|end| end + by)
}

fn grid_lines([from, to]: [f64; 2], most: f64) -> impl Iterator<Item = f64> {
    let mut step = 1.0;
    while (to - from) / step > most {
        step *= 2.0;
    }
    let (first, last) = (ceil(from / step), floor(to / step));
    core::iter::successors(Some(first), |line| Some(line + 1.0))
        .take_while(move |&line| line <= last)
        .map(move |line| line * step)
}

fn short(number: f64) -> String {
    const TOO_LARGE: f64 = 1e9;
    let size = if number < 0.0 { -number } else { number };
    if size > TOO_LARGE {
        return to_text(number).iter().copied().map(char::from).collect();
    }
    let hundredths = to_int((size - number::trunc(size)) * 100.0 + 0.5) as u64;
    let hundredths = size as u64 * 100 + hundredths;
    let sign = if number < 0.0 && hundredths > 0 { "-" } else { "" };
    let text = format!("{sign}{}.{:02}", hundredths / 100, hundredths % 100);
    text.trim_end_matches('0').trim_end_matches('.').into()
}

#[derive(Default)]
struct Shows {
    area: bool,
    slope: bool,
    roots: bool,
    table: bool,
}

struct Plot {
    text: String,
    view: View,
    angles: Angles,
    shows: Shows,
    command: Option<String>,
    message: Option<&'static str>,
}

impl Plot {
    fn curves(&self) -> Vec<&[u8]> {
        let curves = self.text.split(';').map(|curve| curve.trim_matches(' ').as_bytes());
        let curves = curves.map(|curve| &curve[..curve.len().min(LONGEST_CURVE)]);
        curves.filter(|curve| !curve.is_empty()).take(MOST_CURVES).collect()
    }

    fn fit(&mut self) {
        let (view, angles) = (self.view, self.angles);
        let columns = (0..SIZE[0]).step_by(2);
        let values = self.curves().into_iter().flat_map(|curve| {
            columns.clone().filter_map(move |column| graph::value(curve, view.x_at(column, SIZE[0]), angles))
        });
        let ends = values.fold(None, |ends: Option<[f64; 2]>, y| {
            let [low, high] = ends.unwrap_or([y; 2]);
            Some([if y < low { y } else { low }, if y > high { y } else { high }])
        });
        if let Some([low, high]) = ends {
            let [low, high] = if high - low < 1e-9 { [low - 1.0, high + 1.0] } else { [low, high] };
            let margin = (high - low) * 0.10;
            self.view.y = [low - margin, high + margin];
        }
    }

    fn numbers<const COUNT: usize>(&self, text: &str) -> Option<[f64; COUNT]> {
        let mut words = text.split(' ').filter(|word| !word.is_empty());
        let mut numbers = [0.0; COUNT];
        for number in &mut numbers {
            *number = graph::value(words.next()?.as_bytes(), 0.0, self.angles)?;
        }
        Some(numbers)
    }

    fn range(&self, text: &str) -> Option<[f64; 2]> {
        self.numbers(text).filter(|[from, to]| to > from)
    }

    fn run_command(&mut self, command: &str, canvas: &Canvas) {
        match command.trim_start_matches(' ') {
            "int" => self.shows.area ^= true,
            "der" => self.shows.slope ^= true,
            "root" => self.shows.roots ^= true,
            "table" | "tbl" => self.shows.table ^= true,
            "deg" => self.angles = Angles::Degrees,
            "rad" => self.angles = Angles::Radians,
            "fit" => self.fit(),
            "reset" => self.view = FIRST_VIEW,
            "save" => {
                let is_saved = files::save_picture("PLOT.BMP", canvas.pixels(), SIZE[0] as usize);
                self.message = Some(if is_saved { "saved PLOT.BMP" } else { "save FAILED" });
            }
            command => {
                if let Some(range) = command.strip_prefix("xr") {
                    self.view.x = self.range(range).unwrap_or(self.view.x);
                } else if let Some(range) = command.strip_prefix("yr") {
                    self.view.y = self.range(range).unwrap_or(self.view.y);
                } else if let Some(factor) = command.strip_prefix("zoom") {
                    let factor = self.numbers(factor).filter(|[factor]| *factor > 0.0);
                    factor.into_iter().for_each(|[factor]| self.view.zoom(factor));
                }
            }
        }
    }

    fn press_in_command(&mut self, mut command: String, key: u8, canvas: &Canvas) {
        match key {
            ESCAPE => return,
            ENTER | b'\r' => return self.run_command(&command, canvas),
            BACK | DELETE => _ = command.pop(),
            b' '..DELETE if command.len() < LONGEST_COMMAND => command.push(key.into()),
            _ => {}
        }
        self.command = Some(command);
    }

    fn press(&mut self, key: u8) -> bool {
        const STEP: f64 = 0.15;
        self.message = None;
        match key {
            ESCAPE | b'`' | b'~' => return false,
            b':' => self.command = Some(String::new()),
            BACK | DELETE => _ = self.text.pop(),
            ENTER | b'\r' => self.fit(),
            TAB => self.view = FIRST_VIEW,
            UP => self.view.y = moved(self.view.y, STEP),
            DOWN => self.view.y = moved(self.view.y, -STEP),
            LEFT => self.view.x = moved(self.view.x, -STEP),
            RIGHT => self.view.x = moved(self.view.x, STEP),
            b' '..DELETE if self.text.len() < LONGEST_TEXT => self.text.push(key.into()),
            _ => {}
        }
        true
    }

    fn draw_grid(&self, surface: &mut Surface) {
        let color = |line: f64| if line == 0.0 { AXIS } else { GRID };
        for line in grid_lines(self.view.x, 24.0) {
            surface.fill(Rect::new(self.view.column(line), TOP, 1, HEIGHT), color(line));
        }
        for line in grid_lines(self.view.y, 16.0) {
            let y = self.view.row(line);
            if (TOP..TOP + HEIGHT).contains(&y) {
                surface.fill(Rect::new(0, y, SIZE[0], 1), color(line));
            }
        }
    }

    fn draw_curve(&self, surface: &mut Surface, color: u32, value: impl Fn(f64) -> Option<f64>) {
        let mut before = None;
        for column in 0..SIZE[0] {
            let y = value(self.view.x_at(column, SIZE[0])).map(|y| self.view.row(y));
            let here = y.filter(|y| (TOP - HEIGHT..TOP + 2 * HEIGHT).contains(y)).map(|y| [column, y]);
            if let Some(here) = here {
                surface.thin_line(before.unwrap_or(here), here, color);
            }
            before = here;
        }
    }

    fn draw_area(&self, surface: &mut Surface, curve: &[u8]) {
        let axis = self.view.row(0.0);
        for column in 0..SIZE[0] {
            if let Some(y) = graph::value(curve, self.view.x_at(column, SIZE[0]), self.angles) {
                let y = self.view.row(y);
                let column = Rect::between([column, y.min(axis)], [column + 1, y.max(axis).saturating_add(1)]);
                surface.fill(column.and(Rect::new(0, TOP, SIZE[0], HEIGHT)), AREA);
            }
        }
    }

    fn draw_roots(&self, surface: &mut Surface, curve: &[u8], y: i32) {
        const MOST_ROOTS: usize = 16;
        const MOST_NAMED: usize = 6;
        let roots = graph::roots(curve, self.view.x, SIZE[0].unsigned_abs() * 2, MOST_ROOTS, self.angles);
        let names: Vec<String> = roots.iter().take(MOST_NAMED).map(|&root| short(root)).collect();
        let names = if names.is_empty() { "none in view".into() } else { names.join(", ") };
        let more = if roots.len() > MOST_NAMED { ", ..." } else { "" };
        surface.write([4, y], format!("roots: {names}{more}"), ROOT);
        let axis = self.view.row(0.0);
        for root in roots {
            let mark = Rect::between(
                [self.view.column(root), axis.saturating_sub(6)],
                [self.view.column(root) + 1, axis.saturating_add(7)],
            );
            surface.fill(mark.and(Rect::new(0, TOP, SIZE[0], HEIGHT)), ROOT);
        }
    }

    fn draw_table(&self, surface: &mut Surface, curve: &[u8]) {
        const ROWS: i32 = 14;
        const LINE: i32 = 16;
        const WIDTH: i32 = 150;
        let [x, y] = [SIZE[0] - WIDTH - 4, TOP + 4];
        surface.fill(Rect::new(x, y, WIDTH, (ROWS + 1) * LINE + 8), BAR_COLOR);
        surface.write([x + 8, y + 4], "x", TEXT);
        surface.write([x + 78, y + 4], "f(x)", TEXT);
        for row in 0..ROWS {
            let at = self.view.x_at(row, ROWS);
            let line = y + 22 + row * LINE;
            surface.write([x + 8, line], short(at), DIM);
            let value = graph::value(curve, at, self.angles).map_or("n/a".into(), short);
            surface.write([x + 78, line], value, CURVES[0]);
        }
    }

    fn draw_facts(&self, surface: &mut Surface, curve: &[u8]) {
        const LINE: i32 = 14;
        let mut y = TOP + 3;
        if self.shows.area {
            let area = graph::integral(curve, self.view.x, self.angles).map_or("n/a".into(), short);
            surface.write([4, y], format!("area = {area}"), CURVES[0]);
            y += LINE;
        }
        if self.shows.slope {
            surface.write([4, y], "f'(x)", SLOPE);
            y += LINE;
        }
        if self.shows.roots {
            self.draw_roots(surface, curve, y);
        }
        if self.shows.table {
            self.draw_table(surface, curve);
        }
    }

    fn draw_bars(&self, surface: &mut Surface) {
        surface.fill(Rect::new(0, 0, SIZE[0], BAR), BAR_COLOR);
        surface.write([2, 0], "y=", DIM);
        let mut curve = 0;
        for (x, character) in (18..).step_by(8).zip(self.text.bytes()) {
            let is_end = character == b';';
            surface.write([x, 0], [character], if is_end { DIM } else { CURVES[curve % MOST_CURVES] });
            curve += usize::from(is_end);
        }
        surface.fill(Rect::new(18 + self.text.len() as i32 * 8, 1, 6, 12), CARET);

        let y = SIZE[1] - BAR;
        surface.fill(Rect::new(0, y, SIZE[0], BAR), BAR_COLOR);
        let (text, color, hint, hint_color) = if let Some(command) = &self.command {
            let hint = "int der root table  deg rad  fit reset  xr A B  yr A B  zoom F  save";
            (format!(":{command}"), TEXT, hint, DIM)
        } else {
            let [left, right, bottom, top] =
                [self.view.x[0], self.view.x[1], self.view.y[0], self.view.y[1]].map(short);
            let angles = if self.angles == Angles::Degrees { "  DEG" } else { "" };
            let text = format!("x[{left}, {right}]  y[{bottom}, {top}]{angles}");
            let color = if self.message.is_some() { ROOT } else { DIM };
            (text, DIM, self.message.unwrap_or(":zoom :int :der :root :save  Esc"), color)
        };
        surface.write([2, y], &text, color);
        if self.command.is_some() {
            surface.fill(Rect::new(2 + text.len() as i32 * 8, y + 1, 6, 12), CARET);
        }
        surface.write([SIZE[0] - hint.len() as i32 * 8 - 2, y], hint, hint_color);
    }

    fn draw(&self, surface: &mut Surface) {
        surface.fill(Rect::EVERYTHING, BACKGROUND);
        self.draw_grid(surface);
        let curves = self.curves();
        if let Some(first) = curves.first().filter(|_| self.shows.area) {
            self.draw_area(surface, first);
        }
        for (curve, color) in curves.iter().zip(CURVES) {
            self.draw_curve(surface, color, |x| graph::value(curve, x, self.angles));
        }
        if let Some(first) = curves.first() {
            if self.shows.slope {
                let step = (self.view.x[1] - self.view.x[0]) / f64::from(SIZE[0] * 4);
                self.draw_curve(surface, SLOPE, |x| graph::slope(first, x, step, self.angles));
            }
            self.draw_facts(surface, first);
        }
        self.draw_bars(surface);
    }
}

fn run() -> Result<(), canvas::Error> {
    let mut room = [0; 63];
    let text: &[u8] = match &*program::argument(&mut room) {
        [] | b"demo" => b"5*sin(x); x*x/9-6",
        text => text,
    };
    let mut plot = Plot {
        text: text.iter().copied().map(char::from).filter(char::is_ascii).collect(),
        view: FIRST_VIEW,
        angles: Angles::Radians,
        shows: Shows::default(),
        command: None,
        message: None,
    };
    let mut canvas = Canvas::new(SIZE[0] as u16, SIZE[1] as u16)?;
    loop {
        plot.draw(&mut canvas.surface());
        canvas.show();
        let key = loop {
            match poll_key() {
                Some(key) => break key,
                None => sleep_ms(15),
            }
        };
        match plot.command.take() {
            Some(command) => plot.press_in_command(command, key, &canvas),
            None if plot.press(key) => {}
            None => return Ok(()),
        }
    }
}

ulib::main!(run);
