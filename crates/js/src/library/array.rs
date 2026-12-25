use alloc::vec::Vec;
use core::ops::ControlFlow;

use crate::heap::{Kind, ObjectId, Str, copy};
use crate::library::nth;
use crate::machine::Machine;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

const MAX_DEPTH: usize = 64;
const MAX_LENGTH: f64 = (1 << 24) as f64;
const MAX_MADE_UP: f64 = 1_000_000.0;

struct Turn {
    at: usize,
    value: Value,
    result: Value,
}

impl<H: Host> Machine<H> {
    fn visit(
        &mut self,
        id: ObjectId,
        callback: Value,
        backwards: bool,
        mut each: impl FnMut(Turn) -> Result<ControlFlow<Value>, Stop>,
    ) -> Result<Option<Value>, Stop> {
        let len = self.heap.values(id).len();
        for turn in 0.. {
            let at = if backwards { len.checked_sub(turn + 1) } else { Some(turn) };
            let Some(at) = at else { break };
            let Some(&value) = self.heap.values(id).get(at) else { break };
            let result = self.call(callback, Value::Undefined, &[value, at.into(), Value::Array(id)])?;
            if let ControlFlow::Break(value) = each(Turn { at, value, result })? {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    fn find_in(
        &mut self,
        id: ObjectId,
        callback: Value,
        backwards: bool,
        found: fn(&Turn) -> Value,
    ) -> Result<Option<Value>, Stop> {
        self.visit(id, callback, backwards, |turn| {
            Ok(if turn.result.is_truthy() { ControlFlow::Break(found(&turn)) } else { ControlFlow::Continue(()) })
        })
    }

    fn mapped(&mut self, id: ObjectId, name: &[u8], callback: Value) -> Eval {
        let mut values = Vec::new();
        let mut inner = Vec::new();
        self.visit(id, callback, false, |turn| {
            match name {
                b"map" => push(&mut values, turn.result)?,
                b"flatMap" => push(&mut inner, turn.result)?,
                _ if turn.result.is_truthy() => push(&mut values, turn.value)?,
                _ => {}
            }
            Ok(ControlFlow::Continue(()))
        })?;
        for value in inner {
            self.flatten(value, 1, &mut values)?;
        }
        self.heap.new_array(&values)
    }

    fn flatten(&self, value: Value, depth: usize, into: &mut Vec<Value>) -> Result<(), Stop> {
        let Value::Array(id) = value else { return push(into, value) };
        for &value in self.heap.values(id) {
            match value {
                Value::Array(_) if depth > 1 => self.flatten(value, depth - 1, into)?,
                _ => push(into, value)?,
            }
        }
        Ok(())
    }

    fn reduce(&mut self, id: ObjectId, arguments: &[Value], backwards: bool) -> Eval {
        let len = self.heap.values(id).len();
        let mut turns = 0..len;
        let mut total = arguments.get(1).copied();
        for turn in turns.by_ref() {
            let at = if backwards { len - 1 - turn } else { turn };
            let value = nth(self.heap.values(id), at);
            total = Some(match total {
                Some(total) => {
                    self.call(nth(arguments, 0), Value::Undefined, &[total, value, at.into(), Value::Array(id)])?
                }
                None => value,
            });
        }
        total.ok_or(Stop::Failed("Reduce of empty array with no initial value"))
    }

    fn is_after(&mut self, compare: Option<Value>, a: (Str, Value), b: (Str, Value)) -> Result<bool, Stop> {
        let Some(compare) = compare else { return Ok(self.heap.text(a.0) > self.heap.text(b.0)) };
        let order = self.call(compare, Value::Undefined, &[a.1, b.1])?;
        Ok(self.as_number(order)? > 0.0)
    }

    fn sorted(&mut self, values: &[Value], compare: Value) -> Result<Vec<Value>, Stop> {
        let compare = Some(compare).filter(|&compare| self.heap.is_callable(compare));
        let mut items = Vec::new();
        for &value in values.iter().filter(|value| !matches!(value, Value::Undefined)) {
            let text = if compare.is_some() { Str::EMPTY } else { self.as_text(value)? };
            push(&mut items, (text, value))?;
        }
        let mut merged = copy(&items)?;
        let mut width = 1;
        while width < items.len() {
            for start in (0..items.len()).step_by(2 * width) {
                let (middle, end) = ((start + width).min(items.len()), (start + 2 * width).min(items.len()));
                let (mut left, mut right) = (start, middle);
                for place in &mut merged[start..end] {
                    let takes_right =
                        right < end && (left == middle || self.is_after(compare, items[left], items[right])?);
                    let from = if takes_right { &mut right } else { &mut left };
                    *place = items[*from];
                    *from += 1;
                }
            }
            core::mem::swap(&mut items, &mut merged);
            width *= 2;
        }
        let mut sorted = copy(values)?;
        sorted.fill(Value::Undefined);
        for (place, (_, value)) in sorted.iter_mut().zip(items) {
            *place = value;
        }
        Ok(sorted)
    }

    fn splice_range(&mut self, arguments: &[Value], len: usize) -> Result<(usize, usize), Stop> {
        let start = self.position(nth(arguments, 0), 0, len)?;
        Ok((start, self.position_from_start(nth(arguments, 1), len - start, len - start)?))
    }

    pub fn array_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let receiver = Value::Array(id);
        let len = self.heap.values(id).len();
        let (first, second) = (nth(arguments, 0), nth(arguments, 1));
        Ok(match name {
            b"push" => {
                self.heap.extend(id, arguments)?;
                self.heap.values(id).len().into()
            }
            b"pop" => self.heap.object_mut(id).values.pop().unwrap_or(Value::Undefined),
            b"shift" if len == 0 => Value::Undefined,
            b"shift" => self.heap.object_mut(id).values.remove(0),
            b"unshift" => {
                self.heap.splice(id, 0, 0, arguments)?;
                self.heap.values(id).len().into()
            }
            b"splice" => {
                let (start, count) = self.splice_range(arguments, len)?;
                let removed = self.heap.splice(id, start, count, arguments.get(2..).unwrap_or(&[]))?;
                self.heap.new_array(&removed)?
            }
            b"toSpliced" => {
                let (start, count) = self.splice_range(arguments, len)?;
                let made = self.copy_of(id)?;
                self.heap.splice(made, start, count, arguments.get(2..).unwrap_or(&[]))?;
                Value::Array(made)
            }
            b"toString" | b"toLocaleString" => self.join_values(id, names::COMMA)?.into(),
            b"join" => {
                let separator = if matches!(first, Value::Undefined) { names::COMMA } else { self.as_text(first)? };
                self.join_values(id, separator)?.into()
            }
            b"valueOf" => receiver,
            b"indexOf" | b"includes" => {
                let from = self.position(second, 0, len)?;
                let mut at = from..len;
                if name == b"includes" {
                    at.any(|at| self.heap.is_same_value(self.heap.values(id)[at], first)).into()
                } else {
                    let found = at.find(|&at| self.heap.is_equal(self.heap.values(id)[at], first));
                    found.map_or((-1).into(), Value::from)
                }
            }
            b"lastIndexOf" => {
                let from = match arguments.get(1) {
                    Some(&from) => i64::from(self.as_int(from)?),
                    None => len as i64,
                };
                let end = if from < 0 { from + len as i64 + 1 } else { from + 1 };
                let end = usize::try_from(end).unwrap_or(0).min(len);
                let found = (0..end).rev().find(|&at| self.heap.is_equal(self.heap.values(id)[at], first));
                found.map_or((-1).into(), Value::from)
            }
            b"concat" => {
                let mut values = copy(self.heap.values(id))?;
                for &value in arguments {
                    self.flatten(value, 1, &mut values)?;
                }
                self.heap.new_array(&values)?
            }
            b"slice" => {
                let range = self.range(first, second, len)?;
                let values = copy(&self.heap.values(id)[range])?;
                self.heap.new_array(&values)?
            }
            b"fill" => {
                let range = self.range(second, nth(arguments, 2), len)?;
                self.heap.object_mut(id).values[range].fill(first);
                receiver
            }
            b"copyWithin" => {
                let to = self.position(first, 0, len)?;
                let from = self.range(second, nth(arguments, 2), len)?;
                let count = from.len().min(len - to);
                self.heap.object_mut(id).values.copy_within(from.start..from.start + count, to);
                receiver
            }
            b"reverse" => {
                self.heap.object_mut(id).values.reverse();
                receiver
            }
            b"toReversed" => {
                let made = self.copy_of(id)?;
                self.heap.object_mut(made).values.reverse();
                Value::Array(made)
            }
            b"sort" => {
                let values = copy(self.heap.values(id))?;
                self.heap.object_mut(id).values = self.sorted(&values, first)?;
                receiver
            }
            b"toSorted" => {
                let values = copy(self.heap.values(id))?;
                let values = self.sorted(&values, first)?;
                self.heap.new_array(&values)?
            }
            b"with" => {
                let at = if arguments.is_empty() { Some(0) } else { self.index(first, len)? };
                let at = at.filter(|&at| at < len).ok_or(Stop::Failed("Array.with index out of range"))?;
                let made = self.copy_of(id)?;
                self.heap.object_mut(made).values[at] = second;
                Value::Array(made)
            }
            b"flat" => {
                let depth = if matches!(first, Value::Undefined) { 1.0 } else { self.as_number(first)? };
                let depth = depth as usize;
                if depth == 0 {
                    return self.copy_of(id).map(Value::Array);
                }
                let mut values = Vec::new();
                for at in 0..len {
                    self.flatten(self.heap.values(id)[at], depth.min(MAX_DEPTH), &mut values)?;
                }
                self.heap.new_array(&values)?
            }
            b"forEach" => {
                self.visit(id, first, false, |_| Ok(ControlFlow::Continue(())))?;
                Value::Undefined
            }
            b"map" | b"flatMap" | b"filter" => return self.mapped(id, name, first),
            b"find" => self.find_in(id, first, false, |turn| turn.value)?.unwrap_or(Value::Undefined),
            b"findLast" => self.find_in(id, first, true, |turn| turn.value)?.unwrap_or(Value::Undefined),
            b"findIndex" => self.find_in(id, first, false, |turn| turn.at.into())?.unwrap_or((-1).into()),
            b"findLastIndex" => self.find_in(id, first, true, |turn| turn.at.into())?.unwrap_or((-1).into()),
            b"some" => self.find_in(id, first, false, |turn| turn.result)?.is_some().into(),
            b"every" => {
                let failed = self.visit(id, first, false, |turn| {
                    Ok(if turn.result.is_truthy() {
                        ControlFlow::Continue(())
                    } else {
                        ControlFlow::Break(turn.result)
                    })
                })?;
                failed.is_none().into()
            }
            b"reduce" => return self.reduce(id, arguments, false),
            b"reduceRight" => return self.reduce(id, arguments, true),
            b"at" => self.index(first, len)?.map_or(Value::Undefined, |at| self.heap.values(id)[at]),
            b"hasOwnProperty" => return self.array_has(id, first).map(Value::Bool),
            b"keys" => {
                let made = self.heap.new_array(&[])?;
                for at in 0..len {
                    self.push_onto(made, at.into())?;
                }
                made
            }
            b"values" => Value::Array(self.copy_of(id)?),
            b"entries" => {
                let made = self.heap.new_array(&[])?;
                for at in 0..len {
                    let pair = self.heap.new_array(&[at.into(), nth(self.heap.values(id), at)])?;
                    self.push_onto(made, pair)?;
                }
                made
            }
            _ => return Err(Stop::Failed("unknown array method")),
        })
    }

    pub fn push_onto(&mut self, array: Value, value: Value) -> Result<(), Stop> {
        array.object().map_or(Ok(()), |id| self.heap.push_value(id, value))
    }

    fn copy_of(&mut self, id: ObjectId) -> Result<ObjectId, Stop> {
        let made = self.heap.new_object(Kind::Array)?;
        let values = copy(self.heap.values(id))?;
        self.heap.extend(made, &values)?;
        Ok(made)
    }

    pub fn array_has(&mut self, id: ObjectId, key: Value) -> Result<bool, Stop> {
        let name = self.as_key(key)?;
        let at = usize::try_from(self.as_int(key)?).ok();
        Ok(self.heap.text(name) == b"length" || at.is_some_and(|at| at < self.heap.values(id).len()))
    }

    pub fn is_array(&mut self, arguments: &[Value]) -> Eval {
        Ok(matches!(nth(arguments, 0), Value::Array(_)).into())
    }

    pub fn array_of(&mut self, arguments: &[Value]) -> Eval {
        self.heap.new_array(arguments)
    }

    pub fn make_array(&mut self, arguments: &[Value]) -> Eval {
        let &[Value::Number(len)] = arguments else { return self.heap.new_array(arguments) };
        if !(0.0..=MAX_LENGTH).contains(&len) {
            return Err(Stop::Failed("invalid array length"));
        }
        let made = self.heap.new_object(Kind::Array)?;
        self.heap.resize(made, len as usize)?;
        Ok(Value::Array(made))
    }

    pub fn array_from(&mut self, arguments: &[Value]) -> Eval {
        let (source, map) = (nth(arguments, 0), nth(arguments, 1));
        let made = self.heap.new_array(&[])?;
        let mut items = self.items(source)?;
        let mut left = 0;
        if items.is_nothing()
            && let Value::Object(id) = source
            && let Some(len) = self.heap.get(id, names::LENGTH)
        {
            left = self.as_number(len)?.min(MAX_MADE_UP) as usize;
        }
        let has_map = self.heap.is_callable(map);
        for at in 0_usize.. {
            let value = match self.next(&mut items)? {
                Some(value) => value,
                None if at < left => Value::Undefined,
                None => break,
            };
            let value = if has_map { self.call(map, Value::Undefined, &[value, at.into()])? } else { value };
            self.push_onto(made, value)?;
        }
        Ok(made)
    }
}
