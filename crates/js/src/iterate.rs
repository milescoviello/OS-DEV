use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId, Str};
use crate::machine::Machine;
use crate::parser::push;
use crate::value::Value;
use crate::{Host, Stop, names};

const MAX_TURNS: usize = 2000;

#[derive(Clone, Copy)]
enum Source {
    Values(ObjectId),
    Pairs(ObjectId),
    Bytes(ObjectId),
    Text(Str),
    Keys(ObjectId),
    Indices(ObjectId),
    Iterator { object: Value, next: Value },
    Nothing,
}

pub struct Items {
    source: Source,
    at: usize,
}

impl Items {
    pub fn is_nothing(&self) -> bool {
        matches!(self.source, Source::Nothing)
    }
}

impl<H: Host> Machine<H> {
    fn source(&mut self, value: Value) -> Result<Source, Stop> {
        let id = match value {
            Value::Array(id) => return Ok(Source::Values(id)),
            Value::String(text) => return Ok(Source::Text(text)),
            Value::Object(id) => id,
            _ => return Ok(Source::Nothing),
        };
        match self.heap.object(id).kind {
            Kind::Set => return Ok(Source::Values(id)),
            Kind::Map => return Ok(Source::Pairs(id)),
            Kind::Bytes => return Ok(Source::Bytes(id)),
            _ => {}
        }
        let start = self.member(value, names::ITERATOR_KEY)?;
        if !self.heap.is_callable(start) {
            return Ok(Source::Nothing);
        }
        let object = self.call(start, value, &[])?;
        if let Value::Array(id) = object {
            return Ok(Source::Values(id));
        }
        let next = self.member(object, names::NEXT)?;
        Ok(if self.heap.is_callable(next) { Source::Iterator { object, next } } else { Source::Nothing })
    }

    pub fn items(&mut self, value: Value) -> Result<Items, Stop> {
        Ok(Items { source: self.source(value)?, at: 0 })
    }

    pub fn keys(&self, value: Value) -> Items {
        let source = match self.without_proxies(value) {
            Value::Object(id) => Source::Keys(id),
            Value::Array(id) => Source::Indices(id),
            _ => Source::Nothing,
        };
        Items { source, at: 0 }
    }

    pub fn next(&mut self, items: &mut Items) -> Result<Option<Value>, Stop> {
        let at = items.at;
        items.at += 1;
        Ok(match items.source {
            Source::Values(id) => self.heap.values(id).get(at).copied(),
            Source::Pairs(id) => match self.heap.values(id).get(2 * at..2 * at + 2) {
                Some(&[key, value]) => Some(self.heap.new_array(&[key, value])?),
                _ => None,
            },
            Source::Bytes(id) => self.heap.bytes(id).get(at).map(|&byte| i32::from(byte).into()),
            Source::Text(text) => (at < text.len()).then(|| text.slice(at, at + 1).into()),
            Source::Indices(id) => (at < self.heap.values(id).len()).then(|| at.into()),
            Source::Keys(id) => {
                let keys = &self.heap.object(id).keys;
                let next = (at..keys.len()).find(|&at| !self.heap.is_internal(keys[at]));
                items.at = next.map_or(at, |next| next + 1);
                next.map(|next| keys[next].into())
            }
            Source::Iterator { .. } if at >= MAX_TURNS => return Err(Stop::Failed("iterator did not terminate")),
            Source::Iterator { object, next } => {
                let result = self.call(next, object, &[])?;
                if !matches!(result, Value::Object(_)) || self.member(result, names::DONE)?.is_truthy() {
                    None
                } else {
                    Some(self.member(result, names::VALUE)?)
                }
            }
            Source::Nothing => None,
        })
    }

    pub fn values_of(&mut self, value: Value) -> Result<Vec<Value>, Stop> {
        let mut items = self.items(value)?;
        let mut values = Vec::new();
        while let Some(value) = self.next(&mut items)? {
            push(&mut values, value)?;
        }
        Ok(values)
    }
}
