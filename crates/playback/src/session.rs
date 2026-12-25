use std::collections::BTreeMap;

use testkit::Rng;

const NAMED_KEYS: [(&str, u8); 15] = [
    ("<up>", 0x11),
    ("<down>", 0x12),
    ("<left>", 0x13),
    ("<right>", 0x14),
    ("<pageup>", 0x15),
    ("<pagedown>", 0x16),
    ("<enter>", b'\n'),
    ("<tab>", b'\t'),
    ("<back>", 0x08),
    ("<space>", b' '),
    ("<esc>", 27),
    ("<home>", 0x01),
    ("<end>", 0x05),
    ("<delete>", 0x04),
    ("<shift-tab>", 0x9B),
];
const ESCAPE: u8 = 27;

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub name: String,
    pub sessions: u64,
    seconds: u64,
    keys: Vec<u8>,
    typed: Vec<u8>,
    scan_codes: Vec<u8>,
    uses_mouse: bool,
    slowest_ms: u64,
    argument: String,
    lines: Vec<String>,
    files: Vec<(String, String)>,
}

fn first_key(text: &str) -> Option<(usize, u8)> {
    if let [b'<', b'^', letter @ b'a'..=b'z', b'>', ..] = text.as_bytes() {
        return Some((4, 0x81 + letter - b'a'));
    }
    let named = NAMED_KEYS.iter().find(|(name, _)| text.starts_with(name));
    named.map(|&(name, key)| (name.len(), key)).or_else(|| Some((1, text.bytes().next()?)))
}

fn typed_keys(mut text: &str) -> Vec<u8> {
    let next = || {
        let (len, key) = first_key(text)?;
        text = &text[len..];
        Some(key)
    };
    std::iter::from_fn(next).collect()
}

fn keys(mut text: &str) -> Vec<u8> {
    let mut keys = Vec::new();
    while let Some((len, key)) = first_key(text) {
        match text.as_bytes() {
            [from, b'-', to, ..] if len == 1 && from.is_ascii_alphanumeric() && to.is_ascii_alphanumeric() => {
                keys.extend(*from..=*to);
                text = &text[3..];
            }
            _ => {
                keys.push(key);
                text = &text[len..];
            }
        }
    }
    keys
}

impl Plan {
    fn read(line: &str) -> Self {
        let (settings, typed) = line.split_once(" typed=").unwrap_or((line, ""));
        let (settings, lines) = settings.split_once(" lines=").unwrap_or((settings, ""));
        let mut words = settings.split_whitespace();
        let mut plan = Self { sessions: 4, seconds: 60, slowest_ms: 400, ..Self::default() };
        plan.name = words.next().expect("a program's name").to_owned();
        plan.lines = lines.split(" | ").filter(|line| !line.is_empty()).map(str::to_owned).collect();
        for word in words {
            let (name, value) = word.split_once('=').unwrap_or((word, ""));
            let number = || value.parse().unwrap_or_else(|_| panic!("{word} has no number"));
            match name {
                "keys" => plan.keys = keys(value),
                "codes" => plan.scan_codes = testkit::hex(value),
                "mouse" => plan.uses_mouse = true,
                "slowest" => plan.slowest_ms = number(),
                "seconds" => plan.seconds = number(),
                "sessions" => plan.sessions = number(),
                "arg" => plan.argument = value.replace('+', " "),
                "file" => {
                    let (name, path) = value.split_once(':').expect("file=NAME:PATH");
                    plan.files.push((name.to_owned(), path.to_owned()));
                }
                _ => panic!("{}: what is {word}?", plan.name),
            }
        }
        plan.typed = typed_keys(typed);
        plan.sessions += u64::from(!plan.typed.is_empty());
        plan
    }

    pub fn read_all(text: &str) -> Vec<Self> {
        text.lines().filter(|line| !line.is_empty() && !line.starts_with('#')).map(Self::read).collect()
    }
}

#[derive(Clone, Copy, Default)]
pub struct Mouse {
    pub x: i16,
    pub y: i16,
    pub buttons: u8,
}

/// What happens to a program from outside, by the program's own clock. So a program may ask as often as it likes.
pub struct Session {
    pub start_ms: u64,
    pub end_ms: u64,
    pub keys: Vec<(u64, u8)>,
    pub key_events: Vec<(u64, u16)>,
    pub mouse: Vec<(u64, Mouse)>,
    pub lines: Vec<String>,
    pub argument: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn times(random: &mut Rng, start: u64, end: u64, slowest_ms: u64) -> Vec<u64> {
    let mut time = start + 100;
    let mut times = Vec::new();
    while time < end {
        times.push(time);
        time += 10 + random.next_u64() % slowest_ms;
    }
    times
}

impl Session {
    pub fn new(plan: &Plan, number: u64) -> Self {
        const LAST_MS: u64 = 2000;
        const TYPING_MS: u64 = 60;
        let mut random = Rng::new(number);
        let start_ms = 5000 + random.next_u64() % 100_000;
        let play_end = start_ms + plan.seconds * 1000;
        let mut keys = Vec::new();
        if !plan.typed.is_empty() && number + 1 == plan.sessions {
            let times = times(&mut random, start_ms, play_end, TYPING_MS);
            assert!(times.len() >= plan.typed.len(), "{}: too much to type", plan.name);
            keys = times.into_iter().zip(plan.typed.iter().copied()).collect();
        } else if !plan.keys.is_empty() {
            let times = times(&mut random, start_ms, play_end, plan.slowest_ms);
            keys = times.into_iter().map(|time| (time, random.pick(&plan.keys))).collect();
        }
        keys.extend([(play_end + 500, b'q'), (play_end + 1000, ESCAPE), (play_end + 1500, b'q')]);
        let mut key_events = Vec::new();
        if !plan.scan_codes.is_empty() {
            for time in times(&mut random, start_ms, play_end, plan.slowest_ms) {
                let code = random.pick(&plan.scan_codes).into();
                key_events.extend([(time, code), (time + 10 + random.next_u64() % 500, code | 0x100)]);
            }
            key_events.push((play_end + 500, 1));
            key_events.sort_unstable();
        }
        let mut mouse = Vec::new();
        if plan.uses_mouse {
            for time in times(&mut random, start_ms, play_end, plan.slowest_ms) {
                let [x, y] = [0, 0].map(|_: i32| random.below(420) as i16 - 10);
                mouse.push((time, Mouse { x, y, buttons: random.pick(&[0, 0, 1, 1, 1, 2]) }));
            }
        }
        let read = |(name, path): &(String, String)| {
            (name.clone(), std::fs::read(path).unwrap_or_else(|error| panic!("{path}: {error}")))
        };
        Self {
            start_ms,
            end_ms: play_end + LAST_MS,
            keys,
            key_events,
            mouse,
            lines: plan.lines.clone(),
            argument: plan.argument.clone(),
            files: plan.files.iter().map(read).collect(),
        }
    }
}
