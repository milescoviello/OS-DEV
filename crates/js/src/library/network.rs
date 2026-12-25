use alloc::vec::Vec;

use crate::heap::{Kind, ObjectId, Str};
use crate::host::{Message, Request};
use crate::library::promise::State;
use crate::library::{first_two, nth};
use crate::machine::Machine;
use crate::native::Native;
use crate::parser::push;
use crate::value::Value;
use crate::{Eval, Host, Stop, names};

const OPEN: i32 = 1;
const CLOSING: i32 = 2;
const CLOSED: i32 = 3;

impl<H: Host> Machine<H> {
    fn own(&self, id: ObjectId, name: Str) -> Value {
        self.heap.get(id, name).unwrap_or(Value::Undefined)
    }

    fn own_text(&self, id: ObjectId, name: Str) -> Option<Str> {
        self.own(id, name).as_string()
    }

    pub fn fetch(&mut self, arguments: &[Value]) -> Eval {
        let (url, options) = first_two(arguments);
        let Value::String(url) = url else {
            return self.new_promise(State::Rejected(names::NEEDS_URL.into()));
        };
        if !self.host.has_network() {
            return self.new_promise(State::Rejected(names::NO_NETWORK.into()));
        }
        let (mut method, mut content_type, mut body) = (None, None, None);
        if let Value::Object(options) = options {
            method = self.own_text(options, names::METHOD);
            body = match self.own(options, names::BODY) {
                Value::Undefined | Value::Null => None,
                body => Some(self.as_text(body)?),
            };
            if let Value::Object(headers) = self.own(options, names::HEADERS) {
                content_type = self.own_text(headers, names::CONTENT_TYPE);
                content_type = content_type.or_else(|| self.own_text(headers, names::CONTENT_TYPE_LOWER));
            }
        }
        let text = |text: Option<Str>| text.map(|text| self.heap.text(text));
        let request = Request {
            url: self.heap.text(url),
            method: text(method),
            content_type: text(content_type),
            body: text(body),
        };
        let Some(reply) = self.host.fetch(request) else {
            return self.new_promise(State::Rejected(names::NETWORK_ERROR.into()));
        };
        let body = Value::String(self.heap.string(&reply.body)?);
        let bytes = self.new_bytes(&reply.body)?;
        let response = self.heap.new_object(Kind::Plain)?;
        self.heap.set(response, names::STATUS, reply.status.into())?;
        self.heap.set(response, names::OK, (200..300).contains(&reply.status).into())?;
        for (name, native, carried) in [
            (names::TEXT, Native::ReplyText, body),
            (names::JSON, Native::ReplyJson, body),
            (names::ARRAY_BUFFER, Native::ReplyArrayBuffer, bytes),
            (names::BYTES, Native::ReplyBytes, bytes),
        ] {
            let method = self.bound(native, carried)?;
            self.heap.set(response, name, method)?;
        }
        self.new_promise(State::Fulfilled(Value::Object(response)))
    }

    pub fn reply_text(&mut self, arguments: &[Value]) -> Eval {
        self.new_promise(State::Fulfilled(nth(arguments, 0)))
    }

    pub fn reply_json(&mut self, arguments: &[Value]) -> Eval {
        match self.json_parse(&[nth(arguments, 0)]) {
            Ok(value) => self.new_promise(State::Fulfilled(value)),
            Err(stop) => {
                let reason = self.caught(stop)?;
                self.new_promise(State::Rejected(reason))
            }
        }
    }

    pub fn reply_array_buffer(&mut self, arguments: &[Value]) -> Eval {
        let bytes = self.bytes_of(nth(arguments, 0))?.unwrap_or_default();
        let buffer = self.new_array_buffer(&bytes)?;
        self.new_promise(State::Fulfilled(buffer))
    }

    pub fn reply_bytes(&mut self, arguments: &[Value]) -> Eval {
        let bytes = self.bytes_of(nth(arguments, 0))?.unwrap_or_default();
        let bytes = self.new_bytes(&bytes)?;
        self.new_promise(State::Fulfilled(bytes))
    }

    fn emit(&mut self, id: ObjectId, handler: Str, kind: Str, more: &[(Str, Value)]) -> Result<(), Stop> {
        let handler = self.own(id, handler);
        if !self.heap.is_callable(handler) {
            return Ok(());
        }
        let event = self.heap.new_object(Kind::Plain)?;
        self.heap.set(event, names::TYPE, kind.into())?;
        for &(name, value) in more {
            self.heap.set(event, name, value)?;
        }
        self.call(handler, Value::Object(id), &[Value::Object(event)]).map(drop)
    }

    fn new_connection(&mut self, url: Value, more: &[(Str, Value)]) -> Result<ObjectId, Stop> {
        let connection = self.heap.new_object(Kind::Plain)?;
        self.heap.set(connection, names::URL, url.as_string().unwrap_or(Str::EMPTY).into())?;
        for &(name, value) in [(names::READY_STATE, 0.into())].iter().chain(more) {
            self.heap.set(connection, name, value)?;
        }
        Ok(connection)
    }

    pub fn make_event_source(&mut self, arguments: &[Value]) -> Eval {
        let source = self.new_connection(
            nth(arguments, 0),
            &[
                (names::WITH_CREDENTIALS, false.into()),
                (names::ON_MESSAGE, Value::Undefined),
                (names::ON_ERROR, Value::Undefined),
                (names::ON_OPEN, Value::Undefined),
                (names::CONNECTING, 0.into()),
                (names::OPENED, OPEN.into()),
                (names::CLOSED, 2.into()),
            ],
        )?;
        let close = self.bound(Native::CloseEventSource, Value::Object(source))?;
        self.heap.set(source, names::CLOSE, close)?;
        let run = self.bound(Native::RunEventSource, Value::Object(source))?;
        self.schedule(run, 0)?;
        Ok(Value::Object(source))
    }

    pub fn close_event_source(&mut self, arguments: &[Value]) -> Eval {
        if let Value::Object(source) = nth(arguments, 0) {
            self.heap.set(source, names::READY_STATE, 2.into())?;
        }
        Ok(Value::Undefined)
    }

    pub fn run_event_source(&mut self, arguments: &[Value]) -> Eval {
        let Value::Object(source) = nth(arguments, 0) else { return Ok(Value::Undefined) };
        if self.own(source, names::READY_STATE).as_number() == Some(2.0) {
            return Ok(Value::Undefined);
        }
        let url = self.own_text(source, names::URL);
        let Some(data) = url.and_then(|url| self.host.events(self.heap.text(url))) else {
            self.emit(source, names::ON_ERROR, names::ERROR_EVENT, &[])?;
            return Ok(Value::Undefined);
        };
        self.heap.set(source, names::READY_STATE, OPEN.into())?;
        self.emit(source, names::ON_OPEN, names::OPEN, &[])?;
        let data = self.heap.string(&data)?;
        let details = [
            (names::DATA, data.into()),
            (names::LAST_EVENT_ID, Str::EMPTY.into()),
            (names::ORIGIN, url.map_or(Value::Undefined, Value::from)),
        ];
        self.emit(source, names::ON_MESSAGE, names::MESSAGE, &details)?;
        Ok(Value::Undefined)
    }

    pub fn make_web_socket(&mut self, arguments: &[Value]) -> Eval {
        let queue = self.heap.new_array(&[])?;
        let socket = self.new_connection(
            nth(arguments, 0),
            &[
                (names::BUFFERED_AMOUNT, 0.into()),
                (names::PROTOCOL, Str::EMPTY.into()),
                (names::BINARY_TYPE, names::BLOB.into()),
                (names::ON_OPEN, Value::Undefined),
                (names::ON_MESSAGE, Value::Undefined),
                (names::ON_CLOSE, Value::Undefined),
                (names::ON_ERROR, Value::Undefined),
                (names::SEND_QUEUE, queue),
                (names::CONNECTING, 0.into()),
                (names::OPENED, OPEN.into()),
                (names::CLOSING, CLOSING.into()),
                (names::CLOSED, CLOSED.into()),
            ],
        )?;
        for (name, native) in [(names::SEND, Native::SendMessage), (names::CLOSE, Native::CloseWebSocket)] {
            let method = self.bound(native, Value::Object(socket))?;
            self.heap.set(socket, name, method)?;
        }
        let run = self.bound(Native::RunWebSocket, Value::Object(socket))?;
        self.schedule(run, 0)?;
        Ok(Value::Object(socket))
    }

    pub fn send_message(&mut self, arguments: &[Value]) -> Eval {
        let (socket, message) = first_two(arguments);
        let Value::Object(socket) = socket else { return Ok(Value::Undefined) };
        let state = self.own(socket, names::READY_STATE).as_number().unwrap_or(0.0);
        if state < f64::from(CLOSING) {
            let message = match message {
                Value::Object(id) if matches!(self.heap.object(id).kind, Kind::Bytes | Kind::ArrayBuffer) => {
                    let bytes = self.bytes_of(message)?.unwrap_or_default();
                    self.new_bytes(&bytes)?
                }
                _ => self.as_text(message)?.into(),
            };
            let queue = self.own(socket, names::SEND_QUEUE);
            self.push_onto(queue, message)?;
        }
        Ok(Value::Undefined)
    }

    pub fn close_web_socket(&mut self, arguments: &[Value]) -> Eval {
        if let Value::Object(socket) = nth(arguments, 0) {
            self.heap.set(socket, names::IS_CLOSED, true.into())?;
        }
        Ok(Value::Undefined)
    }

    fn end_web_socket(&mut self, socket: ObjectId, failed: bool) -> Eval {
        self.heap.set(socket, names::READY_STATE, CLOSED.into())?;
        if failed {
            self.emit(socket, names::ON_ERROR, names::ERROR_EVENT, &[])?;
        }
        self.emit(socket, names::ON_CLOSE, names::CLOSE, &[])?;
        Ok(Value::Undefined)
    }

    fn queued(&mut self, socket: ObjectId) -> Result<Vec<Message>, Stop> {
        let mut messages = Vec::new();
        for value in self.values_of(self.own(socket, names::SEND_QUEUE))? {
            let bytes = self.bytes_of(value)?;
            let is_binary = bytes.is_some();
            let data = match (bytes, value) {
                (Some(bytes), _) => bytes,
                (None, Value::String(text)) => crate::heap::copy(self.heap.text(text))?,
                _ => Vec::new(),
            };
            push(&mut messages, Message { is_binary, data })?;
        }
        Ok(messages)
    }

    pub fn run_web_socket(&mut self, arguments: &[Value]) -> Eval {
        let Value::Object(socket) = nth(arguments, 0) else { return Ok(Value::Undefined) };
        if self.own(socket, names::IS_CLOSED).is_truthy() {
            return Ok(Value::Undefined);
        }
        let url = self.own_text(socket, names::URL);
        let Some(connection) = url.and_then(|url| self.host.connect(self.heap.text(url))) else {
            return self.end_web_socket(socket, true);
        };
        self.heap.set(socket, names::READY_STATE, OPEN.into())?;
        self.emit(socket, names::ON_OPEN, names::OPEN, &[])?;
        let sent = self.queued(socket)?;
        let Some(received) = self.host.exchange(connection, &sent) else {
            return self.end_web_socket(socket, true);
        };
        let kind = self.own_text(socket, names::BINARY_TYPE);
        let wants_buffer = kind.is_some_and(|kind| self.heap.is_same(kind, names::ARRAY_BUFFER_TYPE));
        for Message { is_binary, data } in received {
            let data = match (is_binary, wants_buffer) {
                (true, true) => self.new_array_buffer(&data)?,
                (true, false) => self.new_bytes(&data)?,
                (false, _) => self.heap.string(&data)?.into(),
            };
            self.emit(socket, names::ON_MESSAGE, names::MESSAGE, &[(names::DATA, data)])?;
        }
        self.end_web_socket(socket, false)
    }
}
