use alloc::borrow::Cow;
use alloc::format;
use alloc::vec::Vec;
use core::mem::replace;

use shell::arithmetic::evaluate;
use shell::expand::expand_variables;
use shell::pattern::matches_name;
use shell::quote::{mark_quoted, unmark, unmarked};
use shell::split::{command_len, find_and_or};
use shell::{braces, name_len};
use ulib::poll_key;

use super::state::{Input, LoopEnd, Shell, say};
use super::words::{Words, trim_end, trim_start};

pub const MOST_ROUNDS: u32 = 100_000;

fn find(text: &[u8], wanted: &[u8]) -> Option<usize> {
    text.windows(wanted.len()).position(|part| part == wanted)
}

fn split_at<'a>(text: &'a [u8], wanted: &[u8]) -> Option<(&'a [u8], &'a [u8])> {
    let at = find(text, wanted)?;
    Some((&text[..at], &text[at + wanted.len()..]))
}

fn strip_word<'a>(text: &'a [u8], word: &[u8]) -> Option<&'a [u8]> {
    text.strip_prefix(word).filter(|rest| matches!(rest, [] | [b' ', ..])).map(trim_start)
}

fn before_end<'a>(body: &'a [u8], end: &[u8]) -> Option<&'a [u8]> {
    let body = trim_end(trim_end(body).strip_suffix(end)?);
    Some(trim_end(body.strip_suffix(b";").unwrap_or(body)))
}

fn split_statement(text: &[u8]) -> Option<(&[u8], &[u8])> {
    split_at(text, b";")
}

fn function(line: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let len = line.iter().position(|byte| matches!(byte, b' ' | b'('))?;
    let body = trim_start(line[len..].strip_prefix(b"()")?).strip_prefix(b"{")?;
    let mut depth = 1;
    let end = body.iter().position(|byte| {
        depth += i32::from(*byte == b'{') - i32::from(*byte == b'}');
        depth == 0
    })?;
    let is_end = |byte: &u8| matches!(byte, b' ' | b';');
    let inner = &trim_start(&body[..end]);
    let inner = &inner[..inner.len() - inner.iter().rev().take_while(|byte| is_end(byte)).count()];
    let more = &body[end + 1..];
    (len > 0).then(|| (&line[..len], inner, &more[more.iter().take_while(|byte| is_end(byte)).count()..]))
}

struct Round {
    is_last: bool,
    ends_shell: bool,
}

impl Shell {
    fn fail(&mut self, message: &str) -> bool {
        say!(self, message);
        self.status = 1;
        false
    }

    fn ends_early(&self) -> bool {
        self.is_returning || self.has_failed
    }

    pub fn run_input(&mut self, line: &[u8]) -> bool {
        let start = trim_start(line);
        if let Some(script) = start.strip_prefix(b"js -e ") {
            self.run_script(script);
            self.status = 0;
            return false;
        }
        if let Some((name, body, more)) = function(start) {
            self.functions.set(name, body);
            self.status = 0;
            return !more.is_empty() && self.run_input(more);
        }
        let line = mark_quoted(line);
        let mut rest = Some(&line[..]);
        while let Some(text) = rest {
            let len = command_len(text);
            let command = trim_start(&text[..len]);
            rest = (len < text.len()).then(|| &text[len + 1..]);
            if !command.is_empty() && self.run_statement(command) {
                return true;
            }
            if self.ends_early() || self.loop_end.is_some() {
                break;
            }
        }
        false
    }

    fn run_statement(&mut self, command: &[u8]) -> bool {
        match command {
            [b'f', b'o', b'r', b' ', rest @ ..] => self.run_for(trim_start(rest)),
            [b'w', b'h', b'i', b'l', b'e', b' ', rest @ ..] => self.run_while("while", rest),
            [b'u', b'n', b't', b'i', b'l', b' ', rest @ ..] => self.run_while("until", rest),
            [b'i', b'f', b' ', rest @ ..] => self.run_if(trim_start(rest)),
            [b'c', b'a', b's', b'e', b' ', rest @ ..] => self.run_case(trim_start(rest)),
            _ => self.run_and_or(command),
        }
    }

    fn run_and_or(&mut self, line: &[u8]) -> bool {
        let (mut rest, mut runs, mut ends, mut has_skipped) = (Some(line), true, false, false);
        while let Some(text) = rest {
            let operator = find_and_or(text);
            let command = trim_end(trim_start(&text[..operator.unwrap_or(text.len())]));
            rest = operator.map(|at| &text[at + 2..]);
            if !command.is_empty() {
                if runs {
                    ends |= self.run_line(command);
                } else {
                    has_skipped = true;
                }
            }
            if let Some(at) = operator {
                runs = (self.status == 0) == (text[at] == b'&');
            }
        }
        let counts = self.stops_on_failure && self.condition_depth == 0 && self.substitution_depth == 0;
        if counts && !has_skipped && self.status != 0 {
            self.has_failed = true;
        }
        ends
    }

    pub fn assign(&mut self, text: &[u8]) -> i64 {
        let text = trim_start(text);
        let (name, rest) = text.split_at(name_len(text));
        let value_of = |shell: &Self, text: &[u8]| evaluate(text, &|name: &[u8]| shell.number_of(name)).0;
        if name.is_empty() {
            return if text.is_empty() { 0 } else { value_of(self, text) };
        }
        let before = self.number_of(name);
        let (result, value) = match trim_start(rest) {
            [b'+', b'+', ..] => (before, before.wrapping_add(1)),
            [b'-', b'-', ..] => (before, before.wrapping_sub(1)),
            [b'=', next, ..] if *next == b'=' => return value_of(self, text),
            [b'=', rest @ ..] => {
                let value = value_of(self, rest);
                (value, value)
            }
            [operator @ (b'+' | b'-' | b'*' | b'/' | b'%'), b'=', rest @ ..] => {
                let other = value_of(self, rest);
                let value = match operator {
                    b'+' => before.wrapping_add(other),
                    b'-' => before.wrapping_sub(other),
                    b'*' => before.wrapping_mul(other),
                    _ if other == 0 => 0,
                    b'/' => before.wrapping_div(other),
                    _ => before.wrapping_rem(other),
                };
                (value, value)
            }
            _ => return value_of(self, text),
        };
        self.variables.set(name, format!("{value}").as_bytes());
        result
    }

    fn is_interrupted(&mut self) -> bool {
        const CONTROL_C: u8 = 0x83;
        const ESCAPE: u8 = 27;
        let is_interrupted = matches!(poll_key(), Some(CONTROL_C | ESCAPE));
        if is_interrupted {
            say!(self, "\n^C\n");
        }
        is_interrupted
    }

    fn run_body(&mut self, body: &[u8]) -> Round {
        let ends = self.run_input(body);
        Round { is_last: ends || self.ends_early() || self.loop_end.take() == Some(LoopEnd::Break), ends_shell: ends }
    }

    fn count_round(&mut self, name: &str, rounds: &mut u32) -> bool {
        *rounds += 1;
        let is_too_many = *rounds > MOST_ROUNDS;
        if is_too_many {
            say!(self, "\n", name, format!(": stopped at {MOST_ROUNDS} iterations\n"));
        }
        !is_too_many
    }

    fn run_counting_for(&mut self, text: &[u8]) -> bool {
        let mut depth = 0;
        let close = (0..text.len()).find(|&at| {
            let is_end = depth == 0 && text[at..].starts_with(b"))");
            depth = match text[at] {
                b'(' => depth + 1,
                b')' => (depth - 1).max(0),
                _ => depth,
            };
            is_end
        });
        let Some(close) = close else { return self.fail("for: missing '))'\n") };
        let parts = split_statement(&text[..close]).and_then(|(first, rest)| Some((first, split_statement(rest)?)));
        let Some((first, (condition, step))) = parts else { return self.fail("for: ((init; cond; incr))\n") };
        let rest = trim_start(&text[close + 2..]);
        let rest = trim_start(rest.strip_prefix(b";").unwrap_or(rest));
        let Some(body) = strip_word(rest, b"do") else { return self.fail("for: missing 'do'\n") };
        let Some(body) = before_end(body, b"done") else { return self.fail("for: missing 'done'\n") };
        self.assign(first);
        self.loop_depth += 1;
        let (mut rounds, mut ends) = (0, false);
        while self.count_round("for", &mut rounds) && !self.is_interrupted() {
            let condition = trim_start(condition);
            if !condition.is_empty() && evaluate(condition, &|name: &[u8]| self.number_of(name)).0 == 0 {
                break;
            }
            let round = self.run_body(body);
            ends = round.ends_shell;
            if round.is_last {
                break;
            }
            self.assign(step);
        }
        self.loop_depth -= 1;
        ends
    }

    fn run_for(&mut self, text: &[u8]) -> bool {
        if let Some(text) = text.strip_prefix(b"((") {
            return self.run_counting_for(text);
        }
        let mut words = Words(text);
        let name = words.marked().unwrap_or_default();
        let Some(rest) = strip_word(words.rest(), b"in") else {
            return self.fail("for: syntax: for V in WORDS; do CMDS; done\n");
        };
        let Some((list, rest)) = split_statement(rest) else { return self.fail("for: missing ';' before do\n") };
        let Some(body) = strip_word(trim_start(rest), b"do") else { return self.fail("for: missing 'do'\n") };
        let Some(body) = before_end(body, b"done") else { return self.fail("for: missing 'done'\n") };
        let list = self.substitute_commands(list);
        let list = expand_variables(&list, self);
        let list = braces::expand(&list);
        let list = if list.iter().any(|byte| matches!(byte, b'*' | b'?')) {
            Cow::Owned(self.expand_names(&list))
        } else {
            list
        };
        self.loop_depth += 1;
        let mut words = Words(&list);
        let mut ends = false;
        while let Some(word) = words.next() {
            self.variables.set(name, &word);
            let round = self.run_body(body);
            ends = round.ends_shell;
            if round.is_last {
                break;
            }
        }
        self.loop_depth -= 1;
        ends
    }

    fn run_condition(&mut self, condition: &[u8]) -> bool {
        self.condition_depth += 1;
        self.run_input(condition);
        self.condition_depth -= 1;
        self.status == 0
    }

    fn run_if(&mut self, text: &[u8]) -> bool {
        let Some((condition, body)) = split_at(text, b"; then") else { return self.fail("if: missing '; then'\n") };
        let Some(body) = before_end(trim_start(body), b"fi") else { return self.fail("if: missing 'fi'\n") };
        let other_if = split_at(body, b"; elif ").map(|(then, rest)| (then, [b"if ", rest, b"; fi"].concat()));
        let other = || split_at(body, b"; else").map(|(then, rest)| (then, trim_start(rest).to_vec()));
        let (then, other) = other_if.or_else(other).unwrap_or((body, Vec::new()));
        if self.run_condition(condition) { self.run_input(then) } else { !other.is_empty() && self.run_input(&other) }
    }

    fn run_case(&mut self, text: &[u8]) -> bool {
        let Some((word, body)) = split_at(text, b" in ") else { return self.fail("case: missing 'in'\n") };
        let word = expand_variables(word, self).into_owned();
        let word = trim_end(trim_start(&word));
        let Some(body) = trim_end(trim_start(body)).strip_suffix(b"esac") else {
            return self.fail("case: missing 'esac'\n");
        };
        self.status = 0;
        let mut rest = Some(trim_end(body));
        while let Some(text) = rest {
            let (arm, next) = split_at(text, b";;").map_or((text, None), |(arm, next)| (arm, Some(next)));
            rest = next;
            let arm = &arm[arm.iter().take_while(|byte| matches!(byte, b' ' | b';')).count()..];
            let Some((patterns, commands)) = split_at(arm, b")") else { continue };
            let mut patterns = patterns.split(|&byte| byte == b'|').map(|pattern| trim_end(trim_start(pattern)));
            if patterns.any(|pattern| matches_name(pattern, word)) {
                self.run_input(commands);
                return false;
            }
        }
        false
    }

    fn run_while(&mut self, keyword: &str, text: &[u8]) -> bool {
        let complain = |shell: &mut Self, message: &str| {
            say!(shell, keyword);
            shell.fail(message)
        };
        let Some((condition, rest)) = split_statement(trim_start(text)) else {
            return complain(self, ": missing ';' before do\n");
        };
        let Some(body) = strip_word(trim_start(rest), b"do") else { return complain(self, ": missing 'do'\n") };
        let mut body = trim_end(body);
        let mut file = None;
        if !body.ends_with(b"done")
            && let Some(at) = body.iter().rposition(|&byte| byte == b'<')
            && let (before, name) = (trim_end(&body[..at]), trim_start(&body[at + 1..]))
        {
            body = before;
            file = Some(unmarked(name)).filter(|name| before.ends_with(b"done") && !name.is_empty());
        }
        let Some(body) = before_end(body, b"done") else { return complain(self, ": missing 'done'\n") };
        let file_input = file.map(|name| {
            let text = self.read(&name);
            if text.is_none() {
                say!(self, keyword, ": no such file: ", name, "\n");
            }
            Input { text: text.unwrap_or_default(), index: 0 }
        });
        let has_file = file_input.is_some();
        let outer_input = if has_file { replace(&mut self.loop_input, file_input) } else { None };
        let ends = self.run_while_rounds(keyword, condition, body);
        if has_file {
            self.loop_input = outer_input;
        }
        ends
    }

    fn run_while_rounds(&mut self, keyword: &str, condition: &[u8], body: &[u8]) -> bool {
        self.loop_depth += 1;
        let (mut rounds, mut ends) = (0, false);
        while self.count_round(keyword, &mut rounds) && !self.is_interrupted() {
            if self.run_condition(condition) != (keyword == "while") {
                break;
            }
            let round = self.run_body(body);
            ends = round.ends_shell;
            if round.is_last {
                break;
            }
        }
        self.loop_depth -= 1;
        ends
    }

    pub fn call_function(&mut self, body: &[u8], arguments: &[u8]) {
        const NAMES: [&[u8]; 11] = [b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"@", b"#"];
        let before = NAMES.map(|name| self.variables.get(name).map(<[u8]>::to_vec));
        let arguments = trim_start(arguments);
        self.variables.set(b"@", arguments);
        let mut words = Words(arguments);
        let mut count = 0;
        for name in &NAMES[..9] {
            let word = words.marked();
            count += u8::from(word.is_some());
            self.variables.set(name, word.unwrap_or_default());
        }
        self.variables.set(b"#", format!("{count}").as_bytes());
        let hidden_before = self.hidden_variables.len();
        self.function_depth += 1;
        let body = body.to_vec();
        self.run_input(&body);
        self.function_depth -= 1;
        self.is_returning = false;
        while self.hidden_variables.len() > hidden_before
            && let Some((name, value)) = self.hidden_variables.pop()
        {
            self.restore(&name, value);
        }
        for (name, value) in NAMES.into_iter().zip(before) {
            self.restore(name, value);
        }
    }

    fn restore(&mut self, name: &[u8], value: Option<Vec<u8>>) {
        match value {
            Some(value) => self.variables.set(name, &value),
            None => self.variables.remove(name),
        }
    }

    pub fn set_unmarked(&mut self, name: &[u8], value: &[u8]) {
        let mut value = value.to_vec();
        unmark(&mut value);
        self.variables.set(name, &value);
    }
}
