use alloc::vec::Vec;

use crate::ast::Ast;
use crate::heap::{Heap, ObjectId, ScopeId, Str};
use crate::value::Value;

const FIRST_SYMBOL: u32 = 15;

pub struct Timer {
    pub callback: Option<Value>,
    pub delay: i64,
    pub id: i32,
}

pub struct Machine<H> {
    pub host: H,
    pub heap: Heap,
    pub ast: Ast,
    pub depth: usize,
    pub new_target: Value,
    pub generated: Option<ObjectId>,
    pub document: Option<ObjectId>,
    pub object_class: Option<ObjectId>,
    pub array_class: Option<ObjectId>,
    pub promise_class: Option<ObjectId>,
    pub handlers: Option<ObjectId>,
    pub timers: Vec<Timer>,
    pub last_timer: i32,
    pub last_symbol: u32,
    pub random: u64,
    pub location: Vec<u8>,
    pub global: Option<ScopeId>,
    pub output: Vec<u8>,
    pub room: usize,
}

impl<H> Machine<H> {
    pub fn new(host: H, limit: usize) -> Self {
        Self {
            host,
            heap: Heap::empty(limit),
            ast: Ast::default(),
            depth: 0,
            new_target: Value::Undefined,
            generated: None,
            document: None,
            object_class: None,
            array_class: None,
            promise_class: None,
            handlers: None,
            timers: Vec::new(),
            last_timer: 0,
            last_symbol: FIRST_SYMBOL,
            random: 0,
            location: Vec::new(),
            global: None,
            output: Vec::new(),
            room: 0,
        }
    }

    pub fn print_text(&mut self, text: Str) {
        let len = text.len().min(self.room - self.output.len());
        if self.output.try_reserve(len).is_ok() {
            self.output.extend_from_slice(&self.heap.text(text)[..len]);
        }
    }
}
