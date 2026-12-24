use crate::heap::{Kind, ObjectId, Str};
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::native::Native;
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

#[derive(Clone, Copy)]
pub enum State {
    Pending,
    Fulfilled(Value),
    Rejected(Value),
}

impl State {
    fn stored(self) -> [Value; 2] {
        match self {
            Self::Pending => [0.into(), Value::Undefined],
            Self::Fulfilled(value) => [1.into(), value],
            Self::Rejected(reason) => [2.into(), reason],
        }
    }
}

impl<H: Host> Machine<H> {
    pub fn new_promise(&mut self, state: State) -> Eval {
        let promise = self.heap.new_object(Kind::Promise)?;
        self.heap.extend(promise, &state.stored())?;
        self.heap.object_mut(promise).constructor = self.promise_class;
        Ok(Value::Object(promise))
    }

    pub fn promise_state(&self, promise: ObjectId) -> State {
        let (state, value) = first_two(self.heap.values(promise));
        match state {
            Value::Number(1.0) => State::Fulfilled(value),
            Value::Number(2.0) => State::Rejected(value),
            _ => State::Pending,
        }
    }

    fn state_of(&self, value: Value) -> State {
        self.heap.of_kind(value, Kind::Promise).map_or(State::Fulfilled(value), |promise| self.promise_state(promise))
    }

    fn settle(&mut self, promise: ObjectId, state: State) {
        self.heap.object_mut(promise).values.copy_from_slice(&state.stored());
    }

    pub fn bound(&mut self, native: Native, carried: Value) -> Eval {
        let function = self.new_native(native)?;
        let bound = self.heap.new_object(Kind::Bound)?;
        self.heap.extend(bound, &[function, Value::Undefined, carried])?;
        Ok(Value::Object(bound))
    }

    fn pending(&self, value: Value) -> Option<ObjectId> {
        let promise = self.heap.of_kind(value, Kind::Promise)?;
        matches!(self.promise_state(promise), State::Pending).then_some(promise)
    }

    fn settle_by(&mut self, function: Value, this: Value, promise: ObjectId) -> Result<(), Stop> {
        let resolve = self.bound(Native::Resolve, Value::Object(promise))?;
        let reject = self.bound(Native::Reject, Value::Object(promise))?;
        if let Err(stop) = self.call(function, this, &[resolve, reject]) {
            let reason = self.caught(stop)?;
            if self.pending(Value::Object(promise)).is_some() {
                self.settle(promise, State::Rejected(reason));
            }
        }
        Ok(())
    }

    fn thenable(&self, value: Value) -> Option<Value> {
        let Value::Object(id) = value else { return None };
        self.heap.get(id, names::THEN).filter(|&then| self.heap.is_callable(then))
    }

    pub fn adopt_thenable(&mut self, value: Value) -> Eval {
        if self.thenable(value).is_some() { self.promise_resolved(&[value]) } else { Ok(value) }
    }

    pub fn resolve(&mut self, arguments: &[Value]) -> Eval {
        let (promise, value) = first_two(arguments);
        if let Some(promise) = self.pending(promise) {
            match self.thenable(value) {
                Some(then) => self.settle_by(then, value, promise)?,
                None => self.settle(promise, self.state_of(value)),
            }
        }
        Ok(Value::Undefined)
    }

    pub fn reject(&mut self, arguments: &[Value]) -> Eval {
        let (promise, reason) = first_two(arguments);
        if let Some(promise) = self.pending(promise) {
            self.settle(promise, State::Rejected(reason));
        }
        Ok(Value::Undefined)
    }

    pub fn make_promise(&mut self, arguments: &[Value]) -> Eval {
        let promise = self.new_promise(State::Pending)?;
        if let (Some(id), Some(&start)) = (promise.object(), arguments.first()) {
            self.settle_by(start, Value::Undefined, id)?;
        }
        Ok(promise)
    }

    pub fn promise_resolved(&mut self, arguments: &[Value]) -> Eval {
        let value = nth(arguments, 0);
        if self.heap.of_kind(value, Kind::Promise).is_some() {
            return Ok(value);
        }
        let promise = self.new_promise(State::Pending)?;
        self.resolve(&[promise, value])?;
        Ok(promise)
    }

    pub fn promise_rejected(&mut self, arguments: &[Value]) -> Eval {
        self.new_promise(State::Rejected(nth(arguments, 0)))
    }

    fn react(&mut self, callback: Value, value: Value) -> Eval {
        match self.call(callback, Value::Undefined, &[value]) {
            Ok(value) => self.promise_resolved(&[value]),
            Err(stop) => {
                let reason = self.caught(stop)?;
                self.new_promise(State::Rejected(reason))
            }
        }
    }

    pub fn promise_method(&mut self, id: ObjectId, name: &[u8], arguments: &[Value]) -> Eval {
        let state = self.promise_state(id);
        let (first, second) = first_two(arguments);
        let (fulfilled, rejected) = match name {
            b"then" => (first, second),
            b"catch" => (Value::Undefined, first),
            b"finally" => {
                if self.heap.is_callable(first)
                    && let Err(stop) = self.call(first, Value::Undefined, &[])
                {
                    let reason = self.caught(stop)?;
                    return self.new_promise(State::Rejected(reason));
                }
                return self.new_promise(state);
            }
            _ => return Err(Stop::Failed("no such Promise method")),
        };
        match state {
            State::Fulfilled(value) if self.heap.is_callable(fulfilled) => self.react(fulfilled, value),
            State::Rejected(reason) if self.heap.is_callable(rejected) => self.react(rejected, reason),
            _ => self.new_promise(state),
        }
    }

    pub fn promise_all(&mut self, arguments: &[Value]) -> Eval {
        let mut values = self.values_of(nth(arguments, 0))?;
        for value in &mut values {
            *value = match self.state_of(*value) {
                State::Fulfilled(value) => value,
                State::Pending => Value::Undefined,
                rejected @ State::Rejected(_) => return self.new_promise(rejected),
            };
        }
        let values = self.heap.new_array(&values)?;
        self.new_promise(State::Fulfilled(values))
    }

    pub fn promise_any(&mut self, arguments: &[Value]) -> Eval {
        let mut reasons = self.values_of(nth(arguments, 0))?;
        for value in &mut reasons {
            *value = match self.state_of(*value) {
                State::Rejected(reason) => reason,
                State::Pending => Value::Undefined,
                fulfilled @ State::Fulfilled(_) => return self.new_promise(fulfilled),
            };
        }
        let reasons = self.heap.new_array(&reasons)?;
        let error = self.new_error(names::AGGREGATE_ERROR, names::ALL_REJECTED)?;
        self.heap.set(error, names::ERRORS, reasons)?;
        self.new_promise(State::Rejected(Value::Object(error)))
    }

    pub fn promise_race(&mut self, arguments: &[Value]) -> Eval {
        for value in self.values_of(nth(arguments, 0))? {
            match self.state_of(value) {
                State::Pending => {}
                state => return self.new_promise(state),
            }
        }
        self.new_promise(State::Pending)
    }

    pub fn promise_all_settled(&mut self, arguments: &[Value]) -> Eval {
        let mut values = self.values_of(nth(arguments, 0))?;
        for value in &mut values {
            let (status, name, result) = match self.state_of(*value) {
                State::Rejected(reason) => (names::REJECTED, names::REASON, reason),
                State::Fulfilled(value) => (names::FULFILLED, names::VALUE, value),
                State::Pending => (names::FULFILLED, names::VALUE, Value::Undefined),
            };
            let record = self.heap.new_object(Kind::Plain)?;
            self.heap.set(record, names::STATUS, status.into())?;
            self.heap.set(record, name, result)?;
            *value = Value::Object(record);
        }
        let values = self.heap.new_array(&values)?;
        self.new_promise(State::Fulfilled(values))
    }

    pub fn new_error(&mut self, name: Str, message: Str) -> Result<ObjectId, Stop> {
        let error = self.heap.new_object(Kind::Plain)?;
        self.heap.set(error, names::MESSAGE, message.into())?;
        self.heap.set(error, names::NAME, name.into())?;
        Ok(error)
    }

    pub fn make_error(&mut self, name: Str, arguments: &[Value]) -> Eval {
        let message = match nth(arguments, 0) {
            Value::Undefined => Str::EMPTY,
            message => self.as_text(message)?,
        };
        self.new_error(name, message).map(Value::Object)
    }
}
