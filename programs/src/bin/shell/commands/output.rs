use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use shell::arithmetic::number;
use shell::quote::unmarked;
use ulib::{files, poll_key, sleep_ms};

use super::super::words::{Words, trim_end};
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("echo", Anything, echo),
    ("printf", Something, print_formatted),
    ("sleep", Something, sleep),
    ("tee", Something, tee),
    ("xargs", Something, run_with_words),
];

fn echo(shell: &mut Shell, rest: &[u8]) {
    let text = unmarked(rest);
    match text.strip_prefix(b"-n") {
        Some([]) => {}
        Some([b' ', text @ ..]) => say!(shell, text),
        _ => say!(shell, text, "\n"),
    }
}

fn escaped(text: &[u8]) -> (u8, usize) {
    let digits = |text: &[u8], base, most| {
        let digits = text.iter().take(most).map_while(|&byte| char::from(byte).to_digit(base));
        digits.fold((0_u32, 0), |(value, len), digit| (value * base + digit, len + 1))
    };
    match text {
        [b'x', rest @ ..] if !rest.is_empty() => {
            let (value, len) = digits(rest, 16, 2);
            (value as u8, len + 1)
        }
        [b'0'..=b'7', ..] => {
            let (value, len) = digits(text, 8, 3);
            (value as u8, len)
        }
        [byte, ..] => {
            let byte = match byte {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'e' | b'E' => 27,
                b'a' => 7,
                b'b' => 8,
                b'f' => 12,
                b'v' => 11,
                other => *other,
            };
            (byte, 1)
        }
        [] => (b'\\', 0),
    }
}

struct Field {
    is_left: bool,
    has_zeros: bool,
    width: usize,
    kind: u8,
}

impl Field {
    fn parse(text: &[u8]) -> (Self, usize) {
        const WIDEST: usize = 2569;
        let flags = text.iter().take_while(|byte| matches!(byte, b'-' | b'0')).count();
        let digits = text[flags..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        let width = text[flags..flags + digits]
            .iter()
            .fold(0, |width: usize, digit| width.saturating_mul(10).saturating_add((digit - b'0').into()));
        let kind = text.get(flags + digits).copied().unwrap_or(0);
        let [is_left, has_zeros] = b"-0".map(|flag| text[..flags].contains(&flag));
        (Self { is_left, has_zeros, width: width.min(WIDEST), kind }, (flags + digits + 1).min(text.len()))
    }

    fn takes_argument(&self) -> bool {
        b"scdixXou".contains(&self.kind)
    }

    fn is_number(&self) -> bool {
        b"dixXou".contains(&self.kind)
    }

    fn text(&self, argument: Option<&Vec<u8>>) -> Vec<u8> {
        let argument = argument.map_or(&b""[..], |argument| argument);
        let value = number(argument) as i32;
        let text = match self.kind {
            b's' => return argument.to_vec(),
            b'c' => return argument.iter().take(1).copied().collect(),
            b'd' | b'i' => format!("{value}"),
            b'x' => format!("{value:x}"),
            b'X' => format!("{value:X}"),
            b'o' => format!("{value:o}"),
            b'u' => format!("{}", value.cast_unsigned()),
            0 => String::from("%"),
            kind => return [b'%', kind].to_vec(),
        };
        text.into_bytes()
    }

    fn padded(&self, text: &[u8]) -> Vec<u8> {
        let missing = self.width.saturating_sub(text.len());
        if self.is_left {
            [text, &b" ".repeat(missing)].concat()
        } else if self.has_zeros && self.is_number() {
            let (sign, digits) = text.split_at(usize::from(text.starts_with(b"-")));
            [sign, &b"0".repeat(missing), digits].concat()
        } else {
            [&b" ".repeat(missing), text].concat()
        }
    }
}

fn print_once(shell: &mut Shell, format: &[u8], arguments: &[Vec<u8>]) -> usize {
    let mut used = 0;
    let mut rest = format;
    while let [byte, after @ ..] = rest {
        rest = match (byte, after) {
            (b'\\', [_, ..]) => {
                let (byte, len) = escaped(after);
                if byte != 0 {
                    say!(shell, [byte]);
                }
                &after[len..]
            }
            (b'%', [b'%', after @ ..]) => {
                say!(shell, "%");
                after
            }
            (b'%', [_, ..]) => {
                let (field, len) = Field::parse(after);
                let text = field.text(arguments.get(used));
                say!(shell, field.padded(&text));
                used += usize::from(field.takes_argument() && used < arguments.len());
                &after[len..]
            }
            _ => {
                say!(shell, [*byte]);
                after
            }
        };
    }
    used
}

fn print_formatted(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let format = words.next().unwrap_or_default();
    let arguments: Vec<_> = core::iter::from_fn(|| words.next()).collect();
    let mut arguments = &arguments[..];
    loop {
        let used = print_once(shell, &format, arguments);
        arguments = &arguments[used..];
        if used == 0 || arguments.is_empty() {
            return;
        }
    }
}

fn sleep(shell: &mut Shell, rest: &[u8]) {
    const MOST_SECONDS: i64 = 300;
    const STEP_MS: u32 = 50;
    const CONTROL_C: u8 = 0x83;
    const ESCAPE: u8 = 27;
    const INTERRUPTED: i32 = 130;
    let mut words = Words(rest);
    let seconds = words.digits().unwrap_or(0).min(MOST_SECONDS) as u32;
    let tenths = match words.0 {
        [b'.', digit @ b'0'..=b'9', ..] => u32::from(digit - b'0'),
        _ => 0,
    };
    let mut left = seconds * 1000 + tenths * 100;
    while left > 0 {
        let step = left.min(STEP_MS);
        sleep_ms(step);
        left -= step;
        if matches!(poll_key(), Some(CONTROL_C | ESCAPE)) {
            say!(shell, "^C\n");
            shell.status = INTERRUPTED;
            return;
        }
    }
}

fn tee(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    let names: Vec<_> = core::iter::from_fn(|| words.next()).collect();
    let Some((input, names)) = names.split_last().filter(|(_, names)| !names.is_empty()) else {
        return say!(shell, "usage: cmd | tee <file>...\n");
    };
    if let Some(text) = shell.read(input) {
        for name in names {
            files::write(name, &text);
        }
        say!(shell, text);
    }
}

fn run_with_words(shell: &mut Shell, rest: &[u8]) {
    let rest = trim_end(Words(rest).rest());
    let Some(at) = rest.iter().rposition(|&byte| byte == b' ') else {
        return say!(shell, "usage: cmd | xargs <command>...\n");
    };
    let Some(text) = shell.read(&rest[at + 1..]) else { return };
    let is_space = |byte: &u8| matches!(byte, b' ' | b'\n' | b'\t' | b'\r');
    let mut line = trim_end(&rest[..at]).to_vec();
    for word in text.split(is_space).filter(|word| !word.is_empty()) {
        line.push(b' ');
        line.extend_from_slice(word);
    }
    shell.run_input(&line);
}
