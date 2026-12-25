use alloc::borrow::Cow;
use alloc::vec::Vec;

use shell::expand::{expand_home, expand_variables};
use shell::pattern::matches_name;
use shell::quote::{mark_quoted, substitution, unmarked};
use shell::split::find_here_document;
use shell::{braces, quote};
use ulib::system::{self, Name};
use ulib::{files, process};

use super::state::{Shell, say};
use super::words::{Words, trim_end, trim_start};

pub const PIPE_FILE: &[u8] = b"PIPE.TMP";
const HERE_STRING_FILE: &[u8] = b"/tmp/HERESTR";
const HERE_DOCUMENT_FILE: &[u8] = b"/tmp/HEREDOC";

struct Redirect {
    file: Vec<u8>,
    appends: bool,
}

fn take_redirect(line: &mut Vec<u8>) -> Option<Redirect> {
    let at = line.iter().position(|&byte| byte == b'>')?;
    let after = line.split_off(at);
    let appends = after.starts_with(b">>");
    let file = unmarked(trim_end(trim_start(&after[1 + usize::from(appends)..])));
    line.truncate(trim_end(line).len());
    (!file.is_empty()).then_some(Redirect { file, appends })
}

fn take_here_string(line: &mut Vec<u8>) {
    const OPERATOR: &[u8] = b"<<<";
    if let Some(at) = line.windows(OPERATOR.len()).position(|part| part == OPERATOR) {
        let text = unmarked(trim_start(&line[at + OPERATOR.len()..]));
        files::write(HERE_STRING_FILE, &[trim_end(&text), b"\n"].concat());
        line.truncate(trim_end(&line[..at]).len());
        line.extend_from_slice(&[b" ", HERE_STRING_FILE].concat());
    }
}

/// A command gets the name of its input file as the last word.
fn take_input_file(line: &mut Vec<u8>) {
    if let Some(at) = line.iter().position(|&byte| byte == b'<') {
        let file = Words(&line[at + 1..]).marked().map(<[u8]>::to_vec);
        line.truncate(trim_end(&line[..at]).len());
        if let Some(file) = file {
            line.push(b' ');
            line.extend_from_slice(&file);
        }
    }
}

impl Shell {
    pub fn substitute_commands<'a>(&mut self, text: &'a [u8]) -> Cow<'a, [u8]> {
        const DEEPEST: usize = 8;
        let next = |text: &[u8], from: usize| {
            (from..text.len()).find(|&at| text[at..].starts_with(b"$(") && text.get(at + 2) != Some(&b'('))
        };
        if self.substitution_depth >= DEEPEST || next(text, 0).is_none() {
            return Cow::Borrowed(text);
        }
        let mut out = Vec::new();
        let mut index = 0;
        while let Some(at) = next(text, index) {
            out.extend_from_slice(&text[index..at]);
            let (command, len) = substitution(&text[at + 2..]);
            index = at + 2 + len;
            self.substitution_depth += 1;
            let output = self.capture(|shell| _ = shell.run_input(command));
            self.substitution_depth -= 1;
            let len = output.len() - output.iter().rev().take_while(|&&byte| byte == b'\n').count();
            out.extend(output[..len].iter().map(|&byte| if byte == b'\n' { b' ' } else { byte }));
        }
        out.extend_from_slice(&text[index..]);
        Cow::Owned(out)
    }

    pub fn expand_names(&self, text: &[u8]) -> Vec<u8> {
        const MOST_BYTES: usize = 8191;
        let list = files::list(MOST_BYTES);
        let names = || {
            let first_word = |line| Words(line).marked().filter(|name: &&[u8]| !name.ends_with(b"/"));
            list.split(|byte| matches!(byte, b'\n' | b'\r')).filter_map(first_word)
        };
        let mut out: Vec<&[u8]> = Vec::new();
        let mut words = Words(text);
        while let Some(word) = words.marked() {
            let before = out.len();
            if word.iter().any(|byte| matches!(byte, b'*' | b'?')) {
                out.extend(names().filter(|name| matches_name(word, name)));
            }
            if out.len() == before {
                out.push(word);
            }
        }
        out.join(&b' ')
    }

    fn expand_alias(&self, line: &mut Vec<u8>) {
        let len = line.iter().position(|&byte| byte == b' ').unwrap_or(line.len());
        if let Some(meaning) = self.aliases.get(&line[..len]) {
            let meaning = meaning.to_vec();
            line.splice(..len, meaning);
        }
    }

    pub fn run_line(&mut self, line: &[u8]) -> bool {
        let line = mark_quoted(line);
        let line = self.substitute_commands(&line);
        let mut line = expand_variables(&line, self).into_owned();
        self.expand_alias(&mut line);
        let line = expand_home(&line);
        let mut line = braces::expand(&line).into_owned();
        if line.starts_with(b"((") {
            return self.run_command(&line);
        }
        if line.iter().any(|byte| matches!(byte, b'*' | b'?')) {
            line = self.expand_names(&line);
        }
        let redirect = take_redirect(&mut line);
        take_here_string(&mut line);
        take_input_file(&mut line);
        if self.shows_commands && !line.is_empty() {
            say!(self, "+ ", unmarked(&line), "\n");
        }
        if line.contains(&b'|') {
            self.run_pipe(&line, redirect.as_ref());
            return false;
        }
        match redirect {
            Some(redirect) => {
                self.run_into(&line, &redirect);
                false
            }
            None => self.run_command(&line),
        }
    }

    fn run_into(&mut self, line: &[u8], redirect: &Redirect) {
        let output = self.capture(|shell| _ = shell.run_command(line));
        let before = if redirect.appends { Self::content(&redirect.file).unwrap_or_default() } else { Vec::new() };
        files::write(&redirect.file, &[before, output].concat());
    }

    fn run_pipe(&mut self, line: &[u8], redirect: Option<&Redirect>) {
        let count = line.iter().filter(|&&byte| byte == b'|').count();
        for (index, command) in line.split(|&byte| byte == b'|').enumerate() {
            let mut command = trim_end(trim_start(command)).to_vec();
            if command.is_empty() {
                continue;
            }
            if index > 0 {
                command.extend_from_slice(&[b" ", PIPE_FILE].concat());
            }
            if index < count {
                let output = self.capture(|shell| _ = shell.run_command(&command));
                files::write(PIPE_FILE, &output);
            } else if let Some(redirect) = redirect {
                self.run_into(&command, redirect);
            } else {
                self.run_command(&command);
            }
        }
        system::delete(Name(PIPE_FILE));
    }

    pub fn run_script(&mut self, script: &[u8]) {
        const LARGEST_OUTPUT: usize = (1 << 20) - 1;
        let is_written = files::write("JSIN.JS", script);
        let child = if is_written { process::fork() } else { None };
        match child {
            Some(process::Fork::Child) => {
                process::become_program(b"jsrun", b"");
                ulib::program::exit(1);
            }
            Some(process::Fork::Parent { child }) => {
                process::wait_for(child);
                let output = files::read_start("JSOUT.TXT", LARGEST_OUTPUT).unwrap_or_default();
                self.write(&output);
            }
            None => self.error("js: could not start jsrun\n"),
        }
    }

    fn run_here_document<'a>(&mut self, command: &[u8], at: usize, text: Option<&'a [u8]>) -> Option<&'a [u8]> {
        let is_blank = |byte: &u8| matches!(byte, b' ' | b'\t');
        let skip_blanks = |text: &[u8]| text.iter().take_while(|byte| is_blank(byte)).count();
        let operator = &command[at + 2..];
        let ignores_tabs = operator.starts_with(b"-");
        let operator = &operator[usize::from(ignores_tabs)..];
        let operator = &operator[skip_blanks(operator)..];
        let quote = operator.first().copied().filter(|byte| matches!(byte, b'"' | b'\''));
        let operator = &operator[usize::from(quote.is_some())..];
        let is_end = |byte: &u8| quote.map_or_else(|| is_blank(byte), |quote| *byte == quote);
        let len = operator.iter().position(is_end).unwrap_or(operator.len());
        let (end, after) = operator.split_at(len);
        let after = &after[usize::from(quote.is_some() && !after.is_empty())..];
        let mut content = Vec::new();
        let mut rest = text;
        while let Some(text) = rest.filter(|text| !text.is_empty()) {
            let (line, next) = split_line(text);
            rest = next;
            let tabs = if ignores_tabs { line.iter().take_while(|&&byte| byte == b'\t').count() } else { 0 };
            let line = &line[tabs..];
            if line == end {
                break;
            }
            let line = if quote.is_none() { expand_variables(line, self) } else { Cow::Borrowed(line) };
            content.extend_from_slice(&line);
            content.push(b'\n');
        }
        files::write(HERE_DOCUMENT_FILE, &content);
        let after = &after[skip_blanks(after)..];
        self.run_input(&[trim_end(&command[..at]), b" ", HERE_DOCUMENT_FILE, b" ", after].concat());
        rest
    }

    pub fn run_file(&mut self, name: &[u8], is_silent: bool) {
        const DEEPEST: usize = 8;
        if self.source_depth >= DEEPEST {
            if !is_silent {
                say!(self, "source: nested too deep\n");
            }
            self.status = 1;
            return;
        }
        let Some(text) = self.read(name) else {
            if !is_silent {
                self.no_file("source", &quote::unmarked(name));
                self.status = 1;
            }
            return;
        };
        self.source_depth += 1;
        let mut rest = Some(&text[..]);
        while let Some(text) = rest.filter(|text| !text.is_empty()) {
            let (line, next) = split_line(text);
            rest = next;
            let line = &line[line.iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count()..];
            if !line.is_empty() && !line.starts_with(b"#") {
                match find_here_document(line) {
                    Some(at) => rest = self.run_here_document(line, at, next),
                    None => _ = self.run_input(line),
                }
            }
            if self.is_returning || self.has_failed {
                break;
            }
        }
        self.reset_flow();
        self.source_depth -= 1;
    }

    pub fn reset_flow(&mut self) {
        self.is_returning = false;
        self.loop_end = None;
        self.has_failed = false;
    }
}

fn split_line(text: &[u8]) -> (&[u8], Option<&[u8]>) {
    match text.iter().position(|&byte| byte == b'\n') {
        Some(end) => (&text[..end], Some(&text[end + 1..])),
        None => (text, None),
    }
}
