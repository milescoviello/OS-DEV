use alloc::format;
use alloc::vec::Vec;

use shell::arithmetic::number;
use shell::condition::evaluate;
use shell::quote::unmarked;
use ulib::Color::*;
use ulib::console::read_line;
use ulib::system::{Name, chdir};
use ulib::{clipboard, files};

use super::super::state::LoopEnd;
use super::super::words::{Words, trim_end};
use super::Takes::*;
use super::{Command, Shell, say};

pub const COMMANDS: &[Command] = &[
    ("help", Nothing, help),
    ("set", Anything, set),
    ("env", Nothing, set),
    ("export", Something, set),
    ("local", Something, set_local),
    ("read", Something, read),
    ("unset", Something, unset),
    ("true", Nothing, |_, _| {}),
    ("false", Nothing, |shell, _| shell.status = 1),
    ("test", Something, |shell, rest| test(shell, rest, false)),
    ("[", Something, |shell, rest| test(shell, rest, true)),
    ("alias", Anything, alias),
    ("unalias", Something, unalias),
    ("source", Something, source),
    (".", Something, source),
    ("clip", Anything, clip),
    ("return", Anything, leave_function),
    ("break", Nothing, |shell, _| end_round(shell, LoopEnd::Break)),
    ("continue", Nothing, |shell, _| end_round(shell, LoopEnd::Continue)),
];

fn help(shell: &mut Shell, _: &[u8]) {
    for line in include_str!("help.txt").split_inclusive('\n') {
        match line.split_once(':').filter(|(label, _)| !label.contains(' ')) {
            Some((label, rest)) => {
                shell.write_in(Cyan, format!("{label}:"));
                say!(shell, rest);
            }
            None => say!(shell, line),
        }
    }
}

fn split_assignment(text: &[u8]) -> (&[u8], Option<&[u8]>) {
    let end = text.iter().position(|byte| matches!(byte, b'=' | b' ')).unwrap_or(text.len());
    (&text[..end], text[end..].strip_prefix(b"="))
}

fn show_variables(shell: &mut Shell) {
    let variables = shell.variables.0.clone();
    for (name, value) in &variables {
        shell.write_in(Cyan, name);
        shell.write_in(Grey, "=");
        say!(shell, value, "\n");
    }
    if variables.is_empty() {
        say!(shell, "(no variables set)\n");
    }
}

fn set(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    match words.rest() {
        [] => show_variables(shell),
        [sign @ (b'-' | b'+'), ..] => {
            let is_on = *sign == b'-';
            let flags = words.marked().unwrap_or_default();
            for flag in &flags[1..] {
                match flag {
                    b'x' => shell.shows_commands = is_on,
                    b'e' => shell.stops_on_failure = is_on,
                    _ => {}
                }
            }
            if flags[1..].iter().any(|flag| !matches!(flag, b'x' | b'e')) {
                say!(shell, "set: only -e/-x (and +e/+x) supported\n");
            }
        }
        text => match split_assignment(text) {
            (name, Some(value)) if !name.is_empty() => shell.set_unmarked(name, value),
            _ => say!(shell, "usage: set NAME=value  (or set -x/+x)\n"),
        },
    }
}

fn set_local(shell: &mut Shell, rest: &[u8]) {
    let mut words = Words(rest);
    while let Some(word) = words.marked() {
        let (name, value) = split_assignment(word);
        if name.is_empty() {
            continue;
        }
        if shell.function_depth > 0 {
            let before = shell.variables.get(name).map(<[u8]>::to_vec);
            shell.hidden_variables.push((name.to_vec(), before));
        }
        shell.set_unmarked(name, value.unwrap_or_default());
    }
}

fn next_line(shell: &mut Shell) -> Option<Vec<u8>> {
    const LONGEST: usize = 256;
    let Some(input) = &mut shell.loop_input else { return Some(read_line(&mut [0; LONGEST]).to_vec()) };
    let rest = &input.text[input.index..];
    let len = rest.iter().position(|&byte| byte == b'\n').unwrap_or(rest.len());
    let line = (!rest.is_empty()).then(|| rest[..len].to_vec());
    input.index = (input.index + len + 1).min(input.text.len());
    line
}

fn read(shell: &mut Shell, names: &[u8]) {
    let is_blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let Some(line) = next_line(shell) else {
        shell.status = 1;
        return;
    };
    let names = unmarked(names);
    let mut names = Words(&names);
    let mut rest = &line[..];
    while let Some(name) = names.marked() {
        rest = &rest[rest.iter().take_while(|byte| is_blank(byte)).count()..];
        let len = if names.is_empty() {
            rest.iter().rposition(|byte| !is_blank(byte)).map_or(0, |last| last + 1)
        } else {
            rest.iter().position(is_blank).unwrap_or(rest.len())
        };
        shell.variables.set(name, &rest[..len]);
        rest = &rest[len..];
    }
}

fn unset(shell: &mut Shell, rest: &[u8]) {
    let name = Words(rest).next().unwrap_or_default();
    shell.variables.remove(&name);
}

fn is_file(question: u8, path: &[u8], directory: &[u8]) -> bool {
    let len = files::read_start(path, 1).map(|start| start.len());
    let is_directory = chdir(Name(path)).is_some();
    if is_directory {
        chdir(Name(directory));
    }
    match question {
        b'd' => is_directory,
        b'f' => len.is_some() && !is_directory,
        b's' => len.is_some_and(|len| len > 0) && !is_directory,
        _ => len.is_some() || is_directory,
    }
}

fn test(shell: &mut Shell, rest: &[u8], has_brackets: bool) {
    let mut words = Words(rest);
    let words: Vec<_> = core::iter::from_fn(|| words.next()).collect();
    let mut words: Vec<_> = words.iter().map(|word| &word[..]).collect();
    words.pop_if(|word| has_brackets && word == b"]");
    let is_true = evaluate(&words, &|question, path| is_file(question, path, &shell.directory));
    shell.status = (!is_true).into();
}

fn alias(shell: &mut Shell, rest: &[u8]) {
    let show = |shell: &mut Shell, name: &[u8], meaning: &[u8]| say!(shell, name, "='", meaning, "'\n");
    let text = Words(rest).rest();
    if text.is_empty() {
        let aliases = shell.aliases.0.clone();
        aliases.iter().for_each(|(name, meaning)| show(shell, name, meaning));
        if aliases.is_empty() {
            say!(shell, "(no aliases)\n");
        }
        return;
    }
    let (name, meaning) = split_assignment(text);
    if let Some(meaning) = meaning.filter(|_| !name.is_empty()) {
        shell.aliases.set(name, &unmarked(meaning));
    } else if let Some(meaning) = shell.aliases.get(name).map(<[u8]>::to_vec) {
        show(shell, text, &meaning);
    } else {
        say!(shell, "alias: not set\n");
        shell.status = 1;
    }
}

fn unalias(shell: &mut Shell, rest: &[u8]) {
    let name = Words(rest).next().unwrap_or_default();
    shell.aliases.remove(&name);
}

fn source(shell: &mut Shell, rest: &[u8]) {
    let name = Words(rest).next().unwrap_or_default();
    shell.run_file(&name, false);
}

fn clip(shell: &mut Shell, rest: &[u8]) {
    const LARGEST: usize = 2047;
    let name = trim_end(Words(rest).rest());
    if name.is_empty() {
        let mut room = [0; LARGEST];
        match clipboard::paste(&mut room) {
            [] => say!(shell, "(clipboard empty)\n"),
            text => say!(shell, text, if text.ends_with(b"\n") { "" } else { "\n" }),
        }
    } else if let Some(text) = shell.read_or_complain("clip", name) {
        let text = &text[..text.len().min(LARGEST)];
        clipboard::copy(text);
        say!(shell, format!("copied {} bytes to clipboard\n", text.len()));
    }
}

fn leave_function(shell: &mut Shell, rest: &[u8]) {
    let text = Words(rest).rest();
    if !text.is_empty() {
        shell.status = number(text) as i32;
    }
    shell.is_returning = true;
}

fn end_round(shell: &mut Shell, end: LoopEnd) {
    if shell.loop_depth > 0 {
        shell.loop_end = Some(end);
    }
}
