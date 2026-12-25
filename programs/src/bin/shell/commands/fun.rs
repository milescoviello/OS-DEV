use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use shell::quote::unmarked;
use ulib::system::beep;
use ulib::{files, sleep_ms};

use super::super::words::{Words, lines};
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("beep", Nothing, beep_once),
    ("morse", Something, morse),
    ("rev", Something, reverse),
    ("todo", Anything, todo),
    ("js", Anything, script),
    ("cowsay", Something, cow),
    ("fortune", Nothing, fortune),
    ("genpass", Anything, password),
    ("uuidgen", Nothing, unique_id),
    ("ascii", Nothing, show_ascii),
    ("rot13", Something, rotate),
    ("unmorse", Something, read_morse),
    ("unhex", Something, read_hex),
    ("unbase64", Something, read_base64),
];

fn beep_once(shell: &mut Shell, _: &[u8]) {
    beep(880, 150);
    say!(shell, "beep!\n");
}

const MORSE: [&str; 36] = [
    ".-", "-...", "-.-.", "-..", ".", "..-.", "--.", "....", "..", ".---", "-.-", ".-..", "--", "-.", "---", ".--.",
    "--.-", ".-.", "...", "-", "..-", "...-", ".--", "-..-", "-.--", "--..", "-----", ".----", "..---", "...--",
    "....-", ".....", "-....", "--...", "---..", "----.",
];

fn morse(shell: &mut Shell, text: &[u8]) {
    const TONE_HZ: u32 = 700;
    for byte in unmarked(text) {
        let code = match byte.to_ascii_lowercase() {
            letter @ b'a'..=b'z' => MORSE[usize::from(letter - b'a')],
            digit @ b'0'..=b'9' => MORSE[usize::from(digit - b'0') + 26],
            b' ' => {
                say!(shell, "  ");
                sleep_ms(400);
                continue;
            }
            _ => continue,
        };
        say!(shell, code, " ");
        for sign in code.bytes() {
            beep(TONE_HZ, if sign == b'-' { 240 } else { 80 });
            sleep_ms(80);
        }
        sleep_ms(150);
    }
    say!(shell, "\n");
}

fn reverse(shell: &mut Shell, text: &[u8]) {
    let mut text = unmarked(text);
    text.reverse();
    say!(shell, text, "\n");
}

const LIST: &str = "TODO.TXT";

fn change_todo(shell: &mut Shell, before: &[u8], mut words: Words) -> Option<()> {
    let is_item = |line: &[u8]| matches!(line, [b'[', _, b']', ..]);
    if words.take(b"add ") {
        let text = words.rest();
        if text.is_empty() {
            say!(shell, "usage: todo add <text>\n");
            return Some(());
        }
        files::write(LIST, &[before, b"[ ] ", text, b"\n"].concat());
        say!(shell, "added.\n");
    } else if words.take(b"done ") {
        let number = words.digits().and_then(|number| usize::try_from(number).ok()?.checked_sub(1));
        let line = number.and_then(|number| lines(before).nth(number)).filter(|line| is_item(line));
        let Some(line) = line else {
            say!(shell, "todo: no such item\n");
            return Some(());
        };
        let at = line.as_ptr().addr() - before.as_ptr().addr() + 1;
        let mut text = before.to_vec();
        text[at] = if text[at] == b'x' { b' ' } else { b'x' };
        files::write(LIST, &text);
        say!(shell, "toggled.\n");
    } else if words.rest() == b"clear" {
        let open = lines(before).filter(|line| !line.starts_with(b"[x]"));
        files::write(LIST, &open.flat_map(|line| [line, b"\n"]).collect::<Vec<_>>().concat());
        say!(shell, "cleared completed items.\n");
    } else {
        return None;
    }
    Some(())
}

fn todo(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = 16383;
    let text = files::read_start(LIST, LARGEST).unwrap_or_default();
    if change_todo(shell, &text, Words(rest)).is_some() {
        return;
    }
    if text.is_empty() {
        say!(shell, "  (empty; add with: todo add <text>)\n");
    }
    for (number, line) in (1..).zip(lines(&text)) {
        say!(shell, format!("  {number}. "), line, "\n");
    }
}

fn script(shell: &mut Shell, rest: &[u8]) {
    const DEMO: &[u8] = include_bytes!("demo.js");
    let script = if rest.is_empty() {
        Some(DEMO.to_vec())
    } else if let Some(script) = rest.strip_prefix(b"-e ") {
        Some(script.to_vec())
    } else {
        shell.read_or_complain("js", rest)
    };
    if let Some(script) = script {
        shell.run_script(&script);
    }
}

fn cow(shell: &mut Shell, text: &[u8]) {
    const COW: &str = concat!(
        "        \\   ^__^\n",
        "         \\  (oo)\\_______\n",
        "            (__)\\       )\\/\\\n",
        "                ||----w |\n",
        "                ||     ||\n",
    );
    let text = unmarked(text);
    let line = |sign: &str| format!(" {}\n", sign.repeat(text.len() + 2));
    say!(shell, line("_"), "< ", text, " >\n", line("-"), COW);
}

fn fortune(shell: &mut Shell, _: &[u8]) {
    const FORTUNES: [&str; 10] = [
        "The best way to predict the future is to invent it.  -Alan Kay",
        "Premature optimization is the root of all evil.  -Knuth",
        "There are 2 hard problems in CS: cache invalidation, naming things, and off-by-one errors.",
        "Talk is cheap. Show me the code.  -Linus Torvalds",
        "Simplicity is the ultimate sophistication.  -da Vinci",
        "Weeks of coding can save hours of planning.",
        "It works on my machine.",
        "First, solve the problem. Then, write the code.  -John Johnson",
        "Any sufficiently advanced technology is indistinguishable from magic.  -Clarke",
        "A user interface is like a joke: if you have to explain it, it is not that good.",
    ];
    let index = shell.dice.next() as usize % FORTUNES.len();
    say!(shell, FORTUNES[index], "\n");
}

fn password(shell: &mut Shell, rest: &[u8]) {
    const USUAL: i64 = 16;
    const LONGEST: i64 = 64;
    const LETTERS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789!@#$%&*";
    let len = Words(rest).digits().filter(|&len| len > 0).unwrap_or(USUAL).min(LONGEST);
    let password: Vec<_> = (0..len).map(|_| LETTERS[shell.dice.next() as usize % LETTERS.len()]).collect();
    say!(shell, "  ", password, "\n");
}

fn unique_id(shell: &mut Shell, _: &[u8]) {
    let mut out = String::from("  ");
    for index in 0..36 {
        let mut digit = |first: u32, count: u32| format!("{:x}", first + shell.dice.next() % count);
        match index {
            8 | 13 | 18 | 23 => out.push('-'),
            14 => out.push('4'),
            19 => out.push_str(&digit(8, 4)),
            _ => out.push_str(&digit(0, 16)),
        }
    }
    say!(shell, out, "\n");
}

fn show_ascii(shell: &mut Shell, _: &[u8]) {
    for byte in b' '..=b'~' {
        say!(shell, format!("{byte:3} "), [byte], "  ");
        if (byte - 31) % 6 == 0 {
            say!(shell, "\n");
        }
    }
    say!(shell, "\n");
}

fn rotate(shell: &mut Shell, text: &[u8]) {
    let turn = |byte: u8, first: u8| first + (byte - first + 13) % 26;
    let text = unmarked(text).into_iter().map(|byte| match byte {
        b'A'..=b'Z' => turn(byte, b'A'),
        b'a'..=b'z' => turn(byte, b'a'),
        _ => byte,
    });
    say!(shell, "  ", text.collect::<Vec<_>>(), "\n");
}

fn read_morse(shell: &mut Shell, text: &[u8]) {
    let text = unmarked(text);
    let mut out = Vec::new();
    for word in text.split_inclusive(|byte| !matches!(byte, b'.' | b'-')) {
        let (code, end) = match word.split_last() {
            Some((end, code)) if !matches!(end, b'.' | b'-') => (code, *end),
            _ => (word, 0),
        };
        if let Some(index) = MORSE.iter().position(|known| known.as_bytes() == code) {
            out.push(b"abcdefghijklmnopqrstuvwxyz0123456789"[index]);
        }
        if end == b'/' {
            out.push(b' ');
        }
    }
    say!(shell, "  ", out, "\n");
}

fn read_hex(shell: &mut Shell, text: &[u8]) {
    let digit = |byte: &u8| char::from(*byte).to_digit(16);
    let mut out = Vec::new();
    let mut rest = Words(text).rest();
    while let Some(start) = rest.iter().position(|byte| digit(byte).is_some())
        && let [high, low, after @ ..] = &rest[start..]
        && let (Some(high), Some(low)) = (digit(high), digit(low))
    {
        out.push((high << 4 | low) as u8);
        rest = after;
    }
    say!(shell, "  ", out, "\n");
}

fn read_base64(shell: &mut Shell, text: &[u8]) {
    let is_letter = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
    let text: Vec<_> = Words(text).rest().iter().copied().filter(is_letter).collect();
    say!(shell, "  ", super::coding::decoded(&text), "\n");
}
