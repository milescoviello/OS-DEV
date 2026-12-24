use alloc::boxed::Box;

use crate::heap::{Kind, ObjectId, RegexState, Str};
use crate::library::first_two;
use crate::machine::Machine;
use crate::regex::{Captures, Flags, MAX_GROUPS, Regex};
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

impl<H: Host> Machine<H> {
    pub fn new_regex(&mut self, source: Str, flags: Str) -> Result<ObjectId, Stop> {
        let id = self.heap.new_object(Kind::Regex)?;
        let parsed = Flags::parse(self.heap.text(flags));
        let regex = Regex::new(self.heap.text(source), parsed);
        self.heap.object_mut(id).regex = Some(Box::new(RegexState { regex, last_index: 0 }));
        self.heap.set(id, names::SOURCE, source.into())?;
        self.heap.set(id, names::GLOBAL, parsed.global.into())?;
        self.heap.set(id, names::FLAGS, flags.into())?;
        Ok(id)
    }

    pub fn make_regex(&mut self, arguments: &[Value]) -> Eval {
        let (source, flags) = first_two(arguments);
        let source = match self.heap.of_kind(source, Kind::Regex) {
            Some(regex) => self.heap.get(regex, names::SOURCE).unwrap_or(source),
            None => source,
        };
        let text = |engine: &mut Self, value| match value {
            Value::Undefined => Ok(Str::EMPTY),
            value => engine.as_text(value),
        };
        let (source, flags) = (text(self, source)?, text(self, flags)?);
        self.new_regex(source, flags).map(Value::Object)
    }

    pub fn as_regex(&mut self, value: Value) -> Result<ObjectId, Stop> {
        if let Some(regex) = self.heap.of_kind(value, Kind::Regex) {
            return Ok(regex);
        }
        let source = self.as_text(value)?;
        self.new_regex(source, Str::EMPTY)
    }

    fn regex(&self, id: ObjectId) -> Option<&Regex> {
        self.heap.object(id).regex.as_ref().map(|state| &state.regex)
    }

    pub fn flags(&self, id: ObjectId) -> Flags {
        self.regex(id).map(|regex| regex.flags).unwrap_or_default()
    }

    pub fn group_count(&self, id: ObjectId) -> usize {
        self.regex(id).map_or(0, |regex| regex.groups)
    }

    pub fn group_named(&self, id: ObjectId, name: &[u8]) -> Option<usize> {
        self.regex(id)?.names.iter().position(|known| known.as_deref() == Some(name))
    }

    pub fn search(&self, id: ObjectId, text: Str, from: usize) -> Option<Captures> {
        self.regex(id)?.search(self.heap.text(text), from)
    }

    pub fn captured_text(&self, text: Str, captures: &Captures, group: usize) -> Str {
        captures.group(group).map_or(Str::EMPTY, |range| text.slice(range.start, range.end))
    }

    pub fn captured(&self, text: Str, captures: &Captures, group: usize) -> Value {
        captures.group(group).map_or(Value::Undefined, |range| text.slice(range.start, range.end).into())
    }

    pub fn match_result(&mut self, id: ObjectId, text: Str, captures: &Captures) -> Eval {
        let array = self.heap.new_object(Kind::Array)?;
        for group in 0..=self.group_count(id) {
            self.heap.push_value(array, self.captured(text, captures, group))?;
        }
        let details = self.heap.new_object(Kind::Plain)?;
        self.heap.set(details, names::INDEX, captures.whole().start.into())?;
        let mut groups = Value::Undefined;
        for group in 1..=MAX_GROUPS {
            let Some(name) = self.regex(id).and_then(|regex| regex.names[group].clone()) else { continue };
            let object = match groups.object() {
                Some(object) => object,
                None => self.heap.new_object(Kind::Plain)?,
            };
            groups = Value::Object(object);
            let name = self.heap.string(&name)?;
            self.heap.set(object, name, self.captured(text, captures, group))?;
        }
        self.heap.set(details, names::GROUPS, groups)?;
        self.heap.object_mut(array).match_details = Some(details);
        Ok(Value::Array(array))
    }

    pub fn regex_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let text = match arguments.first() {
            Some(&value) => self.as_text(value)?,
            None => Str::EMPTY,
        };
        if name != b"test" && name != b"exec" {
            return match name {
                b"toString" => {
                    let source = self.heap.get(id, names::SOURCE).and_then(Value::as_string).unwrap_or(Str::EMPTY);
                    let flags = self.heap.get(id, names::FLAGS).and_then(Value::as_string).unwrap_or(Str::EMPTY);
                    let text = [b"/", self.heap.text(source), b"/", self.heap.text(flags)].concat();
                    self.heap.string(&text).map(Value::String)
                }
                _ => Err(Stop::Failed("unknown RegExp method")),
            };
        }
        let is_global = self.flags(id).global;
        let last_index = self.heap.object(id).regex.as_ref().map_or(0, |state| state.last_index);
        let start = usize::try_from(last_index).ok().filter(|&start| is_global && start <= text.len()).unwrap_or(0);
        let captures = self.search(id, text, start);
        if let Some(state) = self.heap.object_mut(id).regex.as_mut().filter(|_| is_global) {
            let next = captures.as_ref().map_or(0, Captures::next_start);
            state.last_index = i32::try_from(next).unwrap_or(0);
        }
        match captures {
            _ if name == b"test" => Ok(captures.is_some().into()),
            Some(captures) => self.match_result(id, text, &captures),
            None => Ok(Value::Null),
        }
    }
}
