use std::fmt::Write;
use std::mem;

use terminal::Terminal;
use testkit::{Fold, Rng};

use crate::files::{Files, Found};
use crate::memory;
use crate::session::{Mouse, Session};
use abi::*;

const FAILED: i64 = -1;
const TICK_MS: u64 = 10;
const LINUX_PROGRAM: i64 = 7;
const EXIT_CODE: i32 = 3;
const SCREEN: u64 = 1;
const SOUND_FRAMES_PER_MS: u64 = 48;
const MOST_CLOCK_READS: u32 = 100_000;
const TASKS: &str = "  [0] ready  (kernel)\n  [3] run    taskman\n  [4] block  shell\n  [12] stop   snake\n";

const CALLS_WITH_NAMES: &[(u32, usize)] = &[
    (SYS_bind, 2),
    (SYS_browse, 1),
    (SYS_crypt, 2),
    (SYS_find, 1),
    (SYS_gunzip, 2),
    (SYS_gzip, 2),
    (SYS_jail, 3),
    (SYS_link, 2),
    (SYS_losetup, 1),
    (SYS_pinghost, 1),
    (SYS_rename, 2),
    (SYS_resolve, 1),
    (SYS_screenshot, 1),
    (SYS_setwall, 1),
    (SYS_sha1, 1),
    (SYS_sha256, 1),
    (SYS_sha512, 1),
    (SYS_spawn, 2),
    (SYS_symlink, 2),
    (SYS_unzip, 1),
    (SYS_ws_open, 1),
];

fn hide_address(word: u64) -> String {
    const LOWEST_ADDRESS: u64 = 0x10000;
    let number = word as i64;
    if number.unsigned_abs() < LOWEST_ADDRESS { number.to_string() } else { "memory".to_owned() }
}

fn outcome(is_done: bool) -> i64 {
    if is_done { 0 } else { FAILED }
}

struct Picture {
    size: [usize; 2],
    pixels: Vec<u32>,
}

pub struct World {
    session: Session,
    now_ms: u64,
    clock_reads: u32,
    terminal: Terminal,
    picture: Option<Picture>,
    clipboard: Vec<u8>,
    sound_end: u64,
    seen_mouse: Mouse,
    files: Files,
    random: Rng,
    lines_read: usize,
    keys_read: usize,
    events_read: usize,
    events: Fold,
    event_text: String,
    shown: u64,
    observations: usize,
    wanted: Option<usize>,
}

fn take_until<T: Copy>(list: &[(u64, T)], read: &mut usize, now: u64) -> Option<T> {
    let &(time, item) = list.get(*read)?;
    (time <= now).then(|| {
        *read += 1;
        item
    })
}

fn date(days: u64) -> [u64; 3] {
    const START_YEAR: u64 = 2026;
    let is_long = |year: u64| year.is_multiple_of(4);
    let (mut year, mut day) = (START_YEAR, days);
    while day >= 365 + u64::from(is_long(year)) {
        day -= 365 + u64::from(is_long(year));
        year += 1;
    }
    let lengths = [31, 28 + u64::from(is_long(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut month = 0;
    while day >= lengths[month] {
        day -= lengths[month];
        month += 1;
    }
    [year, month as u64 + 1, day + 1]
}

impl World {
    pub fn new(session: Session, wanted: Option<usize>) -> Self {
        Self {
            now_ms: session.start_ms,
            files: Files::new(session.files.clone()),
            random: Rng::new(session.start_ms),
            session,
            clock_reads: 0,
            terminal: Terminal::new(),
            picture: None,
            clipboard: Vec::new(),
            sound_end: 0,
            seen_mouse: Mouse::default(),
            lines_read: 0,
            keys_read: 0,
            events_read: 0,
            events: Fold::default(),
            event_text: String::new(),
            shown: 0,
            observations: 0,
            wanted,
        }
    }

    fn note(&mut self, event: &str) {
        self.events.bytes(event.as_bytes());
        let _ = writeln!(self.event_text, "  {event}");
    }

    /// A space looks the same in every colour.
    fn screen(&self) -> impl Iterator<Item = [u8; 3]> {
        let (columns, lines) = self.terminal.size();
        (0..lines).flat_map(move |row| (0..columns).map(move |column| (row, column))).map(|(row, column)| {
            let cell = self.terminal.cell(row, column);
            let color = if cell.glyph == b' ' { 0 } else { cell.color };
            [cell.glyph, color, cell.background.unwrap_or(0xFF)]
        })
    }

    pub fn observe(&mut self, reason: &str) {
        let mut fold = Fold::default();
        fold.bytes(self.screen().collect::<Vec<_>>().as_flattened());
        let (column, row) = self.terminal.cursor();
        fold.bytes(&[column as u8, row as u8, self.terminal.kept().0 as u8, self.terminal.hides_caret().into()]);
        if let Some(picture) = &self.picture {
            fold.words(&picture.pixels);
        }
        let events = self.events.value();
        fold.words(&[events as u32, (events >> 32) as u32]);
        if core::mem::replace(&mut self.shown, fold.value()) == fold.value() {
            self.event_text.clear();
            return;
        }
        println!("{} {:016x} {reason}", self.now_ms, fold.value());
        if self.wanted == Some(self.observations) {
            self.show();
        }
        self.event_text.clear();
        self.observations += 1;
    }

    fn show(&self) {
        print!("{}", self.event_text);
        let (columns, _) = self.terminal.size();
        let cells: Vec<_> = self.screen().collect();
        for row in cells.chunks(columns) {
            let text: String =
                row.iter().map(|&[glyph, ..]| if glyph < 32 { '.' } else { char::from(glyph) }).collect();
            let colors: String =
                row.iter().map(|&[_, color, _]| char::from_digit(color.into(), 16).unwrap_or('?')).collect();
            println!("|{text}|{}", if colors.trim_matches('0').is_empty() { "" } else { &colors });
        }
        println!("cursor {:?}, {} lines above", self.terminal.cursor(), self.terminal.kept().0);
        if let Some(Picture { size: [width, height], pixels }) = &self.picture {
            println!("picture {width}x{height}");
            for row in pixels.chunks(*width) {
                println!("{}", row.iter().map(|pixel| format!("{pixel:06x}")).collect::<Vec<_>>().join(" "));
            }
        }
    }

    fn pass(&mut self, ms: u64) {
        self.now_ms += (ms / TICK_MS + 1) * TICK_MS;
        self.clock_reads = 0;
        if self.now_ms >= self.session.end_ms {
            self.end("time is up");
        }
    }

    pub fn end(&mut self, reason: &str) -> ! {
        self.shown = 0;
        self.observe(reason);
        std::process::exit(0)
    }

    fn write(&mut self, text: &[u8]) -> i64 {
        self.terminal.write(text, &mut |_| ()).expect("memory for the terminal");
        text.len() as i64
    }

    fn read_line(&mut self, out: u64, room: u64) -> i64 {
        self.observe("reads a line");
        let Some(line) = self.session.lines.get(self.lines_read) else { self.end("no more lines") };
        self.lines_read += 1;
        let line = format!("{line}\n");
        self.write(line.as_bytes());
        let line = &line.as_bytes()[..line.len().min(room as usize)];
        memory::write(out, line);
        line.len() as i64
    }

    fn read_clock(&mut self) -> i64 {
        self.clock_reads += 1;
        if self.clock_reads > MOST_CLOCK_READS {
            self.pass(0);
        }
        self.now_ms as i64
    }

    fn print_text(text: &str, out: u64, room: u64) -> i64 {
        let Some(most) = (room as usize).checked_sub(1) else { return FAILED };
        let text = &text.as_bytes()[..text.len().min(most)];
        memory::write(out, text);
        memory::write(out + text.len() as u64, &[0]);
        text.len() as i64
    }

    fn time(&self) -> String {
        let seconds = self.now_ms / 1000 + self.session.start_ms * 977;
        let [year, month, day] = date(seconds / 86_400);
        let [hour, minute, second] = [seconds / 3600 % 24, seconds / 60 % 60, seconds % 60];
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}\n")
    }

    fn mouse_now(&self) -> Mouse {
        let past = self.session.mouse.iter().rev().find(|(time, _)| *time <= self.now_ms);
        past.map(|(_, mouse)| *mouse).unwrap_or_default()
    }

    fn mouse(&self) -> i64 {
        let mouse = self.mouse_now();
        i64::from(mouse.buttons) << 32 | i64::from(mouse.y as u16) << 16 | i64::from(mouse.x as u16)
    }

    fn mouse_moves(&mut self) -> i64 {
        let mouse = self.mouse_now();
        let before = mem::replace(&mut self.seen_mouse, mouse);
        let [right, down] = [mouse.x - before.x, mouse.y - before.y].map(i64::from);
        down << 32 | right & 0xFFFF_FFFF
    }

    fn free_sound_frames(&self) -> u64 {
        const ROOM: u64 = 8192;
        ROOM - self.sound_end.saturating_sub(self.now_ms * SOUND_FRAMES_PER_MS)
    }

    fn play_frames(&mut self, start: u64, count: u64) -> i64 {
        const FRAME: u64 = 4;
        let count = count.min(self.free_sound_frames());
        let mut fold = Fold::default();
        fold.bytes(&memory::read(start, (count * FRAME) as usize));
        self.note(&format!("plays {count} frames: {:016x}", fold.value()));
        self.sound_end = self.sound_end.max(self.now_ms * SOUND_FRAMES_PER_MS) + count;
        count as i64
    }

    fn write_file(&mut self, name: String, bytes: Vec<u8>) -> i64 {
        self.note(&format!("writes {name}: {}", bytes.escape_ascii()));
        let len = bytes.len() as i64;
        if self.files.write(&name, bytes) { len } else { FAILED }
    }

    fn processor_line(&self, name: &str, load: u64) -> String {
        let busy = self.now_ms / 10 * load / 100 + self.now_ms / 1000 % 7 * 5;
        format!(
            "{name} {} 0 {} {} 0 0 0 0 0 0\n",
            busy * 2 / 3,
            busy / 3,
            self.now_ms / 10 - busy.min(self.now_ms / 10)
        )
    }

    fn system_file(&self, name: &str) -> Option<String> {
        const TOTAL_KIB: u64 = 2 << 20;
        let own = |name: &str, load| self.processor_line(name, load);
        match name.strip_prefix("/proc/")? {
            "stat" => Some([own("cpu ", 35), own("cpu0", 60), own("cpu1", 10)].concat()),
            "meminfo" => {
                let free = TOTAL_KIB - 300_000 - self.now_ms * 7;
                Some(format!("MemTotal:  {TOTAL_KIB} kB\nMemFree:  {free} kB\nMemAvailable:  {free} kB\n"))
            }
            process => {
                let number: u64 = process.strip_suffix("/stat")?.parse().ok()?;
                let used = self.now_ms / 10 * number % 1000;
                Some(format!(
                    "{number} (task) S 1 1 1 0 -1 0 0 0 0 0 {used} {number} 0 0 20 0 1 0 5 8192000 {}\n",
                    number * 100
                ))
            }
        }
    }

    fn read_file(&self, name: &str, out: u64, room: u64) -> i64 {
        let system = self.system_file(name).map(String::into_bytes);
        let Some(bytes) = system.as_ref().or_else(|| self.files.read(name)) else { return FAILED };
        let bytes = &bytes[..bytes.len().min(room as usize)];
        memory::write(out, bytes);
        bytes.len() as i64
    }

    fn describe(&self, path: &str, out: u64) -> i64 {
        const WORDS: usize = 18;
        const READ_AND_WRITE: u32 = 0o644;
        let (kind, len) = match self.files.find(path) {
            None => return FAILED,
            Some(Found::Directory) => (0x4000, 0),
            Some(Found::File(len)) => (0x8000, len as u32),
        };
        let time = (self.session.start_ms * 977 + u64::from(len) * 3600) as u32;
        let mut words = [0_u32; WORDS];
        [words[0], words[1], words[2], words[4]] = [kind | READ_AND_WRITE, 1, len, len.div_ceil(512)];
        [words[6], words[8], words[10], words[13]] = [time, time, time, 4096];
        memory::write(out, words.map(u32::to_ne_bytes).as_flattened());
        0
    }

    fn fill_with_random(&mut self, out: u64, len: u64) -> i64 {
        let bytes: Vec<_> = (0..len).map(|_| self.random.byte()).collect();
        memory::write(out, &bytes);
        len as i64
    }

    fn start_picture(&mut self, width: u64, height: u64) -> i64 {
        let size = [width as usize, height as usize];
        self.picture = Some(Picture { size, pixels: vec![0; size[0] * size[1]] });
        0
    }

    fn show_picture(&mut self, from: u64) -> i64 {
        let Some(picture) = &mut self.picture else { return FAILED };
        picture.pixels = memory::read_words(from, picture.pixels.len());
        0
    }

    #[allow(non_upper_case_globals)]
    pub fn answer(&mut self, call: u32, [a, b, c, d, ..]: [u64; 6]) -> i64 {
        let text = memory::read_text;
        match call {
            SYS_write if a == SCREEN => self.write(&memory::read(b, c as usize)),
            SYS_read if a == 0 => self.read_line(b, c),
            SYS_exit => self.end(&format!("exits with {}", a as i32)),
            SYS_clear => {
                self.terminal.clear();
                0
            }
            SYS_setcolor => {
                self.terminal.set_color(a as u8);
                0
            }
            SYS_caret => {
                self.terminal.hide_caret(a as i32 == 0);
                0
            }
            SYS_pollkey => take_until(&self.session.keys, &mut self.keys_read, self.now_ms).map_or(FAILED, i64::from),
            SYS_getkbevent => {
                take_until(&self.session.key_events, &mut self.events_read, self.now_ms).map_or(FAILED, i64::from)
            }
            SYS_setkbmode => 0,
            SYS_mouse => self.mouse(),
            SYS_mouse_rel => self.mouse_moves(),
            SYS_gfx_room => -1,
            SYS_wheel => 0,
            SYS_pcm_avail => self.free_sound_frames() as i64,
            SYS_pcm_stream => self.play_frames(a, b),
            SYS_sleep => {
                self.observe("sleeps");
                self.pass(a);
                0
            }
            SYS_beep => {
                self.note(&format!("beeps at {} Hz for {} ms", a as u32, b as u32));
                self.observe("beeps");
                self.pass(b);
                0
            }
            SYS_uptime_ms => self.read_clock(),
            SYS_time => Self::print_text(&self.time(), b, c),
            SYS_ps => Self::print_text(TASKS, b, c),
            SYS_sysinfo => {
                let summary = format!("RAM:    900 MiB free / 2048 MiB\nuptime: {} s\ntasks:  4\n", self.now_ms / 1000);
                Self::print_text(&summary, b, c)
            }
            SYS_kill => {
                self.note(&format!("ends task {}", a as i32));
                0
            }
            SYS_getpid => 1,
            SYS_linux_run => {
                self.note(&format!("starts {} with {}", text(a), text(b).replace('\x1f', " | ")));
                LINUX_PROGRAM
            }
            SYS_waitpid if a as i64 == LINUX_PROGRAM => {
                memory::write(b, &EXIT_CODE.to_le_bytes());
                LINUX_PROGRAM
            }
            SYS_getarg => Self::print_text(&self.session.argument, a, b),
            SYS_list => Self::print_text(&self.files.list(), b, c),
            SYS_chdir => outcome(self.files.enter(&text(a))),
            SYS_mkdir => {
                self.note(&format!("makes directory {}", text(a)));
                outcome(self.files.make_directory(&text(a)))
            }
            SYS_delete => {
                self.note(&format!("removes {}", text(a)));
                outcome(self.files.remove(&text(a)))
            }
            SYS_statx => self.describe(&text(a), b),
            SYS_getrandom => self.fill_with_random(a, b),
            SYS_gethostname => outcome(Self::print_text("player", a, b) > 0),
            SYS_readfile => self.read_file(&text(a), b, c),
            SYS_writefile => self.write_file(text(a), memory::read(b, c as usize)),
            SYS_clip_get => Self::print_text(&String::from_utf8_lossy(&self.clipboard), a, b),
            SYS_clip_set => {
                self.clipboard = memory::read(a, b as usize);
                self.note(&format!("copies {}", self.clipboard.escape_ascii()));
                0
            }
            SYS_font => {
                let glyphs = font::both_halves()[0];
                memory::write(b, glyphs.as_flattened());
                size_of_val(&glyphs) as i64
            }
            SYS_gfx_init => self.start_picture(a, b),
            SYS_gfx_blit => self.show_picture(a),
            SYS_savebmp => {
                let pixels = memory::read_words(b, (c * d) as usize);
                let mut fold = Fold::default();
                fold.words(&pixels);
                self.note(&format!("saves a {c}x{d} picture as {}: {:016x}", text(a), fold.value()));
                0
            }
            SYS_sbrk => memory::grow_heap(a as i64),
            SYS_mmap => memory::map(a),
            _ => {
                let names = CALLS_WITH_NAMES.iter().find(|(number, _)| *number == call).map_or(0, |(_, count)| *count);
                let words = [a, b, c].into_iter().enumerate();
                let words =
                    words.map(|(at, word)| if at < names && word != 0 { text(word) } else { hide_address(word) });
                self.note(&format!("makes call {call} with {}", words.collect::<Vec<_>>().join(", ")));
                FAILED
            }
        }
    }
}
