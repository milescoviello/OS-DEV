use crate::heap::{Heap, Kind, ObjectId, Str};

#[derive(Clone, Copy, Debug)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Str),
    Object(ObjectId),
    Array(ObjectId),
    Function(ObjectId),
    Native(ObjectId),
    Symbol(u32, Str),
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<i32> for Value {
    fn from(value: i32) -> Self {
        Self::Number(f64::from(value))
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Self {
        Self::Number(value as f64)
    }
}

impl From<Str> for Value {
    fn from(value: Str) -> Self {
        Self::String(value)
    }
}

impl Value {
    pub fn object(self) -> Option<ObjectId> {
        match self {
            Self::Object(id) | Self::Array(id) | Self::Function(id) | Self::Native(id) => Some(id),
            _ => None,
        }
    }

    pub fn is_nullish(self) -> bool {
        matches!(self, Self::Undefined | Self::Null)
    }

    pub fn is_object(self) -> bool {
        self.object().is_some()
    }

    pub fn as_string(self) -> Option<Str> {
        if let Self::String(text) = self { Some(text) } else { None }
    }

    pub fn as_number(self) -> Option<f64> {
        if let Self::Number(number) = self { Some(number) } else { None }
    }

    pub fn is_truthy(self) -> bool {
        match self {
            Self::Undefined | Self::Null => false,
            Self::Bool(value) => value,
            Self::Number(number) => number != 0.0 && !number.is_nan(),
            Self::String(text) => !text.is_empty(),
            _ => true,
        }
    }
}

impl Heap {
    pub fn kind(&self, value: Value) -> Option<Kind> {
        if let Value::Object(id) = value { Some(self.object(id).kind) } else { None }
    }

    pub fn of_kind(&self, value: Value, kind: Kind) -> Option<ObjectId> {
        value.object().filter(|_| self.kind(value) == Some(kind))
    }

    pub fn is_callable(&self, value: Value) -> bool {
        matches!(value, Value::Function(_) | Value::Native(_)) || self.kind(value) == Some(Kind::Bound)
    }

    pub fn is_equal(&self, a: Value, b: Value) -> bool {
        match (a, b) {
            (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => self.is_same(a, b),
            (Value::Symbol(a, _), Value::Symbol(b, _)) => a == b,
            (Value::Object(a), Value::Object(b))
            | (Value::Array(a), Value::Array(b))
            | (Value::Function(a), Value::Function(b))
            | (Value::Native(a), Value::Native(b)) => a == b,
            _ => false,
        }
    }

    pub fn is_same_value(&self, a: Value, b: Value) -> bool {
        matches!((a, b), (Value::Number(a), Value::Number(b)) if a.is_nan() && b.is_nan()) || self.is_equal(a, b)
    }

    pub fn is_internal(&self, key: Str) -> bool {
        self.text(key).starts_with(b"@@")
    }

    pub fn values(&self, id: ObjectId) -> &[crate::value::Value] {
        &self.object(id).values
    }
}
