use super::state::{Shell, say};
use super::words::trim_end;

mod coding;
mod compare;
mod files;
mod fun;
mod language;
mod machine;
mod network;
mod numbers;
mod output;
mod programs;
mod search;
mod text;
mod web;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    Nothing,
    Something,
    Anything,
}

type Command = (&'static str, Takes, fn(&mut Shell, &[u8]));

const GROUPS: [&[Command]; 13] = [
    language::COMMANDS,
    files::COMMANDS,
    text::COMMANDS,
    output::COMMANDS,
    search::COMMANDS,
    compare::COMMANDS,
    coding::COMMANDS,
    numbers::COMMANDS,
    fun::COMMANDS,
    network::COMMANDS,
    web::COMMANDS,
    programs::COMMANDS,
    machine::COMMANDS,
];

impl Shell {
    pub fn run_command(&mut self, line: &[u8]) -> bool {
        const DEEPEST_CALL: usize = 8;
        self.status = 0;
        let len = line.iter().position(|&byte| byte == b' ').unwrap_or(line.len());
        let (name, rest) = line.split_at(len);
        if self.function_depth < DEEPEST_CALL
            && let Some(body) = self.functions.get(name).map(<[u8]>::to_vec)
        {
            self.call_function(&body, rest);
            return false;
        }
        let name_len = shell::name_len(line);
        if name_len > 0 && !line[0].is_ascii_digit() && line.get(name_len) == Some(&b'=') {
            self.set_unmarked(&line[..name_len], &line[name_len + 1..]);
            return false;
        }
        if line.is_empty() {
            return false;
        }
        if let Some(text) = line.strip_prefix(b"((") {
            let text = trim_end(text);
            self.status = (self.assign(text.strip_suffix(b"))").unwrap_or(text)) == 0).into();
            return false;
        }
        if line == b"exit" {
            say!(self, "bye!\n");
            return true;
        }
        let fits = |takes| takes == Takes::Anything || (takes == Takes::Nothing) == rest.is_empty();
        let mut commands = GROUPS.into_iter().flatten();
        match commands.find(|(own, takes, _)| own.as_bytes() == name && fits(*takes)) {
            Some((_, _, run)) => run(self, rest.strip_prefix(b" ").unwrap_or(rest)),
            None => self.run_unknown(line, name),
        }
        false
    }
}
