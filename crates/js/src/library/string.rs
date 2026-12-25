use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId, Str};
use crate::library::nth;
use crate::machine::Machine;
use crate::parser::push;
use crate::regex::Captures;
use crate::value::Value;
use crate::{Eval, Host, Stop};

fn find(text: &[u8], part: &[u8], from: usize) -> Option<usize> {
    (from..=text.len().checked_sub(part.len())?).find(|&at| text[at..].starts_with(part))
}

fn find_last(text: &[u8], part: &[u8], from: usize) -> Option<usize> {
    (0..=from.min(text.len().checked_sub(part.len())?)).rev().find(|&at| text[at..].starts_with(part))
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

#[derive(Clone, Copy)]
struct Pattern {
    regex: Option<ObjectId>,
    text: Str,
}

impl<H: Host> Machine<H> {
    fn trim(&self, text: Str, start: bool, end: bool) -> Value {
        let bytes = self.heap.text(text);
        let is_text = |&byte: &u8| !is_space(byte);
        let to = if end { bytes.iter().rposition(is_text).map_or(0, |last| last + 1) } else { bytes.len() };
        let from = if start { bytes[..to].iter().position(is_text).unwrap_or(to) } else { 0 };
        text.slice(from, to).into()
    }

    pub fn string_method(&mut self, text: Str, name: &[u8], arguments: &[Value]) -> Eval {
        let len = text.len();
        let (first, second) = (nth(arguments, 0), nth(arguments, 1));
        Ok(match name {
            b"toString" | b"valueOf" | b"normalize" => text.into(),
            b"at" => self.index(first, len)?.map_or(Value::Undefined, |at| text.slice(at, at + 1).into()),
            b"charAt" | b"charCodeAt" | b"codePointAt" => {
                let at = crate::number::to_int_or_zero(self.as_number(first)?);
                let at = usize::try_from(at).ok().filter(|&at| at < len);
                match (at, name) {
                    (Some(at), b"charAt") => text.slice(at, at + 1).into(),
                    (Some(at), _) => i32::from(self.heap.text(text)[at]).into(),
                    (None, b"charAt") => Str::EMPTY.into(),
                    (None, b"charCodeAt") => f64::NAN.into(),
                    (None, _) => Value::Undefined,
                }
            }
            b"localeCompare" => {
                let other = self.as_text(first)?;
                (self.heap.text(text).cmp(self.heap.text(other)) as i32).into()
            }
            b"toUpperCase" | b"toLocaleUpperCase" => self.heap.map_text(text, <[u8]>::make_ascii_uppercase)?.into(),
            b"toLowerCase" | b"toLocaleLowerCase" => self.heap.map_text(text, <[u8]>::make_ascii_lowercase)?.into(),
            b"concat" => {
                let mut parts = alloc::vec![text];
                for &value in arguments {
                    let part = self.as_text(value)?;
                    push(&mut parts, part)?;
                }
                self.heap.join(&parts)?.into()
            }
            b"substring" => {
                let start = self.position_from_start(first, 0, len)?;
                let end = self.position_from_start(second, len, len)?;
                text.slice(start.min(end), start.max(end)).into()
            }
            b"slice" => {
                let range = self.range(first, second, len)?;
                text.slice(range.start, range.end).into()
            }
            b"substr" => {
                let start = self.position(first, 0, len)?;
                let count = self.position_from_start(second, len - start, len - start)?;
                text.slice(start, start + count).into()
            }
            b"indexOf" | b"includes" | b"startsWith" => {
                let part = self.as_text(first)?;
                let from = self.position_from_start(second, 0, len)?;
                let (text, part) = (self.heap.text(text), self.heap.text(part));
                match name {
                    b"startsWith" => text[from..].starts_with(part).into(),
                    b"includes" => find(text, part, from).is_some().into(),
                    _ => find(text, part, from).map_or((-1).into(), Value::from),
                }
            }
            b"lastIndexOf" => {
                let part = self.as_text(first)?;
                let from = self.position_from_start(second, len, len)?;
                find_last(self.heap.text(text), self.heap.text(part), from).map_or((-1).into(), Value::from)
            }
            b"endsWith" => {
                let part = self.as_text(first)?;
                let end = self.position_from_start(second, len, len)?;
                self.heap.text(text)[..end].ends_with(self.heap.text(part)).into()
            }
            b"trim" => self.trim(text, true, true),
            b"trimStart" => self.trim(text, true, false),
            b"trimEnd" => self.trim(text, false, true),
            b"repeat" => {
                let count = if arguments.is_empty() { 0 } else { self.as_int(first)? };
                let count = usize::try_from(count).map_err(|_| Stop::Failed("Invalid count value"))?;
                let total = len.checked_mul(count).filter(|&total| total <= self.heap.limit());
                self.heap.cycle_text(text, total.ok_or(Stop::Failed("repeat too large"))?)?.into()
            }
            b"padStart" | b"padEnd" => {
                let padding = if arguments.len() > 1 { self.as_text(second)? } else { crate::names::SPACE };
                let wanted = usize::try_from(self.as_int(first)?).unwrap_or(0);
                if wanted <= len || padding.is_empty() || wanted > self.heap.limit() {
                    return Ok(text.into());
                }
                let padding = self.heap.cycle_text(padding, wanted - len)?;
                self.heap.join(&if name == b"padStart" { [padding, text] } else { [text, padding] })?.into()
            }
            b"search" => {
                let regex = self.as_regex(first)?;
                self.search(regex, text, 0).map_or((-1).into(), |found| found.whole().start.into())
            }
            b"match" => return self.match_text(text, first),
            b"matchAll" => return self.match_all(text, first),
            b"replace" => return self.replace(text, first, second, false),
            b"replaceAll" => return self.replace(text, first, second, true),
            b"split" => {
                let mut parts = self.split(text, first)?;
                if let Ok(limit) = usize::try_from(self.as_int(second)?) {
                    parts.truncate(limit);
                }
                self.heap.new_array(&parts)?
            }
            _ => return Err(Stop::Failed("unknown string method")),
        })
    }

    fn match_text(&mut self, text: Str, pattern: Value) -> Eval {
        let regex = self.as_regex(pattern)?;
        if self.flags(regex).global {
            let mut found = Vec::new();
            let mut from = 0;
            while let Some(captures) = self.search(regex, text, from) {
                let whole = captures.whole();
                push(&mut found, text.slice(whole.start, whole.end).into())?;
                from = captures.next_start();
            }
            return if found.is_empty() { Ok(Value::Null) } else { self.heap.new_array(&found) };
        }
        match self.search(regex, text, 0) {
            Some(captures) => self.match_result(regex, text, &captures),
            None => Ok(Value::Null),
        }
    }

    fn match_all(&mut self, text: Str, pattern: Value) -> Eval {
        let regex = self.as_regex(pattern)?;
        let mut found = Vec::new();
        let mut from = 0;
        while let Some(captures) = self.search(regex, text, from) {
            let result = self.match_result(regex, text, &captures)?;
            push(&mut found, result)?;
            from = captures.next_start();
        }
        self.heap.new_array(&found)
    }

    fn next_match(&self, pattern: Pattern, text: Str, from: usize) -> Option<Captures> {
        match pattern.regex {
            Some(regex) => self.search(regex, text, from),
            None => {
                let at = find(self.heap.text(text), self.heap.text(pattern.text), from)?;
                Some(Captures::of(at..at + pattern.text.len()))
            }
        }
    }

    fn replace(&mut self, text: Str, pattern: Value, replacement: Value, all: bool) -> Eval {
        let regex = self.heap.of_kind(pattern, Kind::Regex);
        let pattern = Pattern { regex, text: if regex.is_some() { Str::EMPTY } else { self.as_text(pattern)? } };
        if regex.is_none() && pattern.text.is_empty() {
            return Ok(text.into());
        }
        let all = all || regex.is_some_and(|regex| self.flags(regex).global);
        let is_function = self.heap.is_callable(replacement);
        let template = if is_function { Str::EMPTY } else { self.as_text(replacement)? };
        let groups = regex.map_or(0, |regex| self.group_count(regex));
        let mut parts = Vec::new();
        let (mut copied, mut from) = (0, 0);
        while let Some(captures) = self.next_match(pattern, text, from) {
            let whole = captures.whole();
            push(&mut parts, text.slice(copied, whole.start))?;
            if is_function {
                let mut arguments = Vec::new();
                for group in 0..=groups {
                    push(&mut arguments, self.captured(text, &captures, group))?;
                }
                push(&mut arguments, whole.start.into())?;
                push(&mut arguments, text.into())?;
                let result = self.call(replacement, Value::Undefined, &arguments)?;
                let result = self.as_text(result)?;
                push(&mut parts, result)?;
            } else {
                self.expand(&mut parts, template, text, &captures, regex)?;
            }
            copied = whole.end;
            from = captures.next_start();
            if !all {
                break;
            }
        }
        push(&mut parts, text.slice(copied, text.len()))?;
        self.heap.join(&parts).map(Value::String)
    }

    fn expand(
        &self,
        parts: &mut Vec<Str>,
        template: Str,
        text: Str,
        captures: &Captures,
        regex: Option<ObjectId>,
    ) -> Result<(), Stop> {
        let bytes = self.heap.text(template);
        let whole = captures.whole();
        let groups = regex.map_or(0, |regex| self.group_count(regex));
        let mut copied = 0;
        let mut at = 0;
        while let Some(dollar) = bytes[at..].iter().position(|&byte| byte == b'$').map(|offset| at + offset) {
            let rest = &bytes[dollar + 1..];
            let mut used = 1;
            let part = match rest.first() {
                Some(b'&') => text.slice(whole.start, whole.end),
                Some(b'$') => template.slice(dollar, dollar + 1),
                Some(b'`') => text.slice(0, whole.start),
                Some(b'\'') => text.slice(whole.end, text.len()),
                Some(digit @ b'1'..=b'9') => {
                    let group = usize::from(digit - b'0');
                    if group <= groups { self.captured_text(text, captures, group) } else { Str::EMPTY }
                }
                Some(b'<') if let (Some(regex), Some(end)) = (regex, rest.iter().position(|&byte| byte == b'>')) => {
                    used = end + 1;
                    let group = self.group_named(regex, &rest[1..end]);
                    group.map_or(Str::EMPTY, |group| self.captured_text(text, captures, group))
                }
                _ => {
                    at = dollar + 1;
                    continue;
                }
            };
            push(parts, template.slice(copied, dollar))?;
            push(parts, part)?;
            at = dollar + 1 + used;
            copied = at;
        }
        push(parts, template.slice(copied, template.len()))
    }

    fn split(&mut self, text: Str, separator: Value) -> Result<Vec<Value>, Stop> {
        let mut parts = Vec::new();
        if matches!(separator, Value::Undefined) {
            push(&mut parts, text.into())?;
            return Ok(parts);
        }
        let regex = self.heap.of_kind(separator, Kind::Regex);
        let pattern = Pattern { regex, text: if regex.is_some() { Str::EMPTY } else { self.as_text(separator)? } };
        let groups = regex.map_or(0, |regex| self.group_count(regex));
        let (mut start, mut from) = (0, 0);
        while let Some(captures) = self.next_match(pattern, text, from) {
            let whole = captures.whole();
            from = captures.next_start();
            if whole.is_empty() && (whole.start <= start || whole.start >= text.len()) {
                continue;
            }
            push(&mut parts, text.slice(start, whole.start).into())?;
            for group in 1..=groups {
                push(&mut parts, self.captured(text, &captures, group))?;
            }
            start = whole.end;
        }
        if start < text.len() || !(regex.is_none() && pattern.text.is_empty()) {
            push(&mut parts, text.slice(start, text.len()).into())?;
        }
        Ok(parts)
    }

    pub fn string_from_codes(&mut self, arguments: &[Value]) -> Eval {
        let mut text = Vec::new();
        for &value in arguments {
            let code = crate::number::to_long(self.as_number(value)?);
            push(&mut text, code as u8)?;
        }
        self.heap.string(&text).map(Value::String)
    }
}
